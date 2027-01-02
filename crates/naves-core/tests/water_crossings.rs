// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where roads and railways cross water (water plan Task 7): the table of the crossings, and the spans of the water
//! the culverts and the fords take.

#![expect(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::indexing_slicing,
    reason = "test code fails loudly, and casts small map positions"
)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

mod waterfix;
use naves_core::bridgekind::{
    BridgeKind, BridgeWater, Choice, Fallback, choose, fit_spanning_bridges,
};
use naves_core::catalog::PieceCatalog;
use naves_core::corridor::WaterClass;
use naves_core::features::{Feature, FeatureKind, Source, WaterStep, classify as classify_tags};
use naves_core::heightmap::Heightmap;
use naves_core::roadnet::BridgeSpan;
use naves_core::roadnet::{
    Rails, RoadGraph, Stretch, build_graph, polyline_length, split_rails, with_bridge_spans,
};
use naves_core::validate::{Rule, Violation};
use naves_core::water::BANK_FREEBOARD_M;
use naves_core::water::beds::{STREAM_SUNK_M, Water, carve};
use naves_core::water::bridges::{
    Added, Deck, OverWater, Planned, Refused, RoadCuts, added_bridges, choose_over_water,
    continued, crossing_covered, cut_roads, join_rail_spans, road_cuts, roads_without_opening,
    under_bridges, unknown_decks,
};
use naves_core::water::crossings::{
    CROSSING_REACH_MAX_M, Crossed, CrossingKind, LeftOut, SpanKind, Spans, WaterCrossing, classify,
    ford_depth, fords, leave_out,
};
use naves_core::water::levels::{Levels, water_levels, water_levels_under};
use naves_core::water::network::{FlowNetwork, Lake, flow_network};
use naves_core::water::pieces::{LakePlanes, surface_objects};
use naves_core::water::stands::{Caps, Stand};
use waterfix::water_catalog;

type Pt = (f64, f64);

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A road way of the given highway tag (and more) with these nodes.
fn road(way: i64, extra: &[(&str, &str)], points: &[(i64, Pt)]) -> Feature {
    let mut all = vec![("highway", "residential")];
    all.extend_from_slice(extra);
    feature(way, classify_tags(&tags(&all)).unwrap(), points)
}

fn feature(way: i64, kind: FeatureKind, points: &[(i64, Pt)]) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind,
        points: points.iter().map(|p| p.1).collect(),
        nodes: points.iter().map(|p| p.0).collect(),
    }
}

fn rail(way: i64, trackbed: bool, points: &[(i64, Pt)]) -> Feature {
    let kind = FeatureKind::Rail {
        set: naves_core::catalog::Family::Rail,
        tracks: 1,
        service: None,
        bridge: false,
        tunnel: false,
        layer: 0,
        trackbed_only: trackbed,
    };
    feature(way, kind, points)
}

fn water(way: i64, class: WaterClass, points: &[(i64, Pt)]) -> Feature {
    water_tagged(way, class, false, points)
}

fn water_tagged(way: i64, class: WaterClass, culvert: bool, points: &[(i64, Pt)]) -> Feature {
    let kind = FeatureKind::Waterway {
        class,
        width_m: None,
        culvert,
        tunnel: culvert,
        intermittent: false,
    };
    feature(way, kind, points)
}

fn ford_node(node: i64, at: Pt) -> Feature {
    Feature {
        id: format!("osm/node/{node}"),
        way_id: node,
        source: Source::Osm,
        kind: FeatureKind::WaterPoint {
            kind: WaterStep::Ford,
            height_m: None,
        },
        points: vec![at],
        nodes: vec![node],
    }
}

/// A heightmap of `cell_m` cells covering `across_m` metres each way, its height by map position.
fn grid(cell_m: f64, across_m: f64, f: impl Fn(f64, f64) -> f64) -> Heightmap {
    let size = (across_m / cell_m) as u32 + 1;
    let mut h = Vec::new();
    for row in 0..size {
        for col in 0..size {
            h.push(f(f64::from(col) * cell_m, f64::from(row) * cell_m) as f32);
        }
    }
    Heightmap {
        size,
        cell_m: cell_m as f32,
        h,
    }
}

fn vertex(map: &Heightmap, x: f64, y: f64) -> f64 {
    let cell = f64::from(map.cell_m);
    let index = (y / cell).round() as usize * map.size as usize + (x / cell).round() as usize;
    f64::from(map.h[index])
}

/// Ground falling gently to the east, so that a west-to-east water keeps its direction.
fn sloped() -> Heightmap {
    grid(2.0, 400.0, |x, _| 100.0 - x * 0.001)
}

struct Map {
    graph: RoadGraph,
    rails: Rails,
    net: FlowNetwork,
    features: Vec<Feature>,
    ford_ways: BTreeSet<i64>,
    base: Heightmap,
}

impl Map {
    fn new(features: Vec<Feature>) -> Map {
        Map::on(features, sloped())
    }

    fn on(features: Vec<Feature>, base: Heightmap) -> Map {
        let (net, _) = flow_network(&features, &[], &base);
        let (graph, rails) = split_rails(&build_graph(&features));
        Map {
            graph,
            rails,
            net,
            features,
            ford_ways: BTreeSet::new(),
            base,
        }
    }

    fn crossings(&self) -> Vec<WaterCrossing> {
        classify(
            &self.graph,
            &self.rails,
            &self.net,
            &self.features,
            &self.ford_ways,
        )
    }

    fn left_out(&self) -> LeftOut {
        self.left_out_but(&|_| false)
    }

    fn left_out_but(&self, covered: &dyn Fn(&WaterCrossing) -> bool) -> LeftOut {
        let crossed = Crossed {
            graph: &self.graph,
            rails: &self.rails,
            net: &self.net,
            features: &self.features,
            tracks: &|_: &Stretch| 1,
            cell_m: f64::from(self.base.cell_m),
        };
        leave_out(&self.crossings(), &crossed, covered)
    }

    fn levels(&self) -> Levels {
        water_levels(&self.net, &self.base).0
    }
}

/// A west-to-east water of `class` at y = 200, way 1.
fn eastward(class: WaterClass) -> Feature {
    water(1, class, &[(1, (20.0, 200.0)), (2, (380.0, 200.0))])
}

/// A road straight north across it at `x`, way `way`.
fn northward(way: i64, x: f64) -> Feature {
    road(
        way,
        &[],
        &[(way * 10, (x, 120.0)), (way * 10 + 1, (x, 280.0))],
    )
}

fn kinds(crossings: &[WaterCrossing]) -> Vec<CrossingKind> {
    crossings.iter().map(|c| c.kind).collect()
}

#[test]
fn an_untagged_road_over_a_river_gets_a_bridge() {
    let map = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    let found = map.crossings();
    assert_eq!(kinds(&found), [CrossingKind::Bridge { added: true }]);
    let c = &found[0];
    assert!(!c.rail);
    assert!(c.line.starts_with("2:"), "{}", c.line);
    assert_eq!(c.reach, "1#0");
    assert!((c.at.0 - 200.0).abs() < 1e-6 && (c.at.1 - 200.0).abs() < 1e-6);
    assert!((c.along_m - 180.0).abs() < 1e-6, "{}", c.along_m);
    assert!((c.angle_deg - 90.0).abs() < 1e-6);
    // a bridge that stands over it takes nothing of the water, one that could not be built leaves a causeway
    assert_eq!(map.left_out_but(&|_| true).spans, Spans::new());
    let causeway = &map.left_out().spans["1#0"];
    assert_eq!(causeway.len(), 1);
    assert_eq!(causeway[0].kind, SpanKind::LeftOut);
    assert!(causeway[0].from_m < 180.0 && causeway[0].to_m > 180.0);
}

#[test]
fn an_untagged_road_over_a_stream_is_a_culvert() {
    for class in [WaterClass::Stream, WaterClass::Creek] {
        let map = Map::new(vec![eastward(class), northward(2, 200.0)]);
        assert_eq!(kinds(&map.crossings()), [CrossingKind::Culvert]);
        let taken = map.left_out();
        let spans = &taken.spans["1#0"];
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].kind, SpanKind::LeftOut);
        // half of the road and 2 m, to each side of the crossing at 180 m
        let half = map.graph.stretches[0].family.width_m() / 2.0 + 2.0;
        assert!((spans[0].from_m - (180.0 - half)).abs() <= 0.3, "{spans:?}");
        assert!((spans[0].to_m - (180.0 + half)).abs() <= 0.3, "{spans:?}");
    }
}

#[test]
fn a_rail_over_a_river_gets_a_rail_bridge() {
    let track = rail(2, false, &[(21, (200.0, 120.0)), (22, (200.0, 280.0))]);
    let map = Map::new(vec![eastward(WaterClass::River), track.clone()]);
    let found = map.crossings();
    assert_eq!(kinds(&found), [CrossingKind::Bridge { added: true }]);
    assert!(found[0].rail);
    // a stream without a bridge goes under the track, and the track's own width says how far
    let map = Map::new(vec![eastward(WaterClass::Stream), track]);
    assert_eq!(kinds(&map.crossings()), [CrossingKind::Culvert]);
    let spans = map.left_out().spans.remove("1#0").unwrap();
    assert!(
        (spans[0].to_m - spans[0].from_m - 2.0 * 4.5).abs() <= 0.5,
        "{spans:?}"
    );
}

#[test]
fn an_abandoned_trackbed_gets_no_bridge_and_a_culvert_under_a_stream() {
    let track = rail(2, true, &[(21, (200.0, 120.0)), (22, (200.0, 280.0))]);
    let map = Map::new(vec![eastward(WaterClass::River), track.clone()]);
    assert_eq!(map.crossings(), []);
    let map = Map::new(vec![eastward(WaterClass::Stream), track]);
    assert_eq!(kinds(&map.crossings()), [CrossingKind::Culvert]);
}

#[test]
fn a_tunnel_and_a_crossing_in_a_lake_are_none() {
    let tunnel = road(
        2,
        &[("tunnel", "yes")],
        &[(21, (200.0, 120.0)), (22, (200.0, 280.0))],
    );
    let map = Map::new(vec![eastward(WaterClass::Stream), tunnel]);
    assert_eq!(map.crossings(), []);
    let mut map = Map::new(vec![eastward(WaterClass::Stream), northward(2, 200.0)]);
    map.net.lakes.push(Lake {
        id: "9".to_string(),
        outline: vec![
            (150.0, 150.0),
            (250.0, 150.0),
            (250.0, 250.0),
            (150.0, 250.0),
            (150.0, 150.0),
        ],
        level_from: vec![vec![(150.0, 150.0), (250.0, 150.0)]],
        holes: Vec::new(),
        intermittent: false,
    });
    assert_eq!(map.crossings(), []);
}

#[test]
fn the_deck_spans_the_bed_under_an_osm_bridge() {
    let bridge = road(
        2,
        &[("bridge", "yes")],
        &[(21, (200.0, 180.0)), (22, (200.0, 220.0))],
    );
    for class in [WaterClass::River, WaterClass::Stream, WaterClass::Creek] {
        let map = Map::new(vec![eastward(class), bridge.clone()]);
        assert_eq!(
            kinds(&map.crossings()),
            [CrossingKind::Bridge { added: false }]
        );
        assert_eq!(
            map.left_out().spans,
            Spans::new(),
            "the bed is dug under the deck"
        );
    }
    // a bridge the build makes as a filled embankment closes the bed: it is a culvert
    let mut map = Map::new(vec![eastward(WaterClass::River), bridge]);
    for stretch in &mut map.graph.stretches {
        stretch.bridge_kind = Some(naves_core::bridgekind::BridgeKind::Embankment);
    }
    assert_eq!(kinds(&map.crossings()), [CrossingKind::Culvert]);
    assert!(!map.left_out().spans.is_empty());
}

#[test]
fn a_ford_tag_follows_its_crossing_when_the_stream_was_moved() {
    // the node is shared by the road and the stream
    let stream = water(
        1,
        WaterClass::River,
        &[(1, (20.0, 200.0)), (5, (200.0, 200.0)), (2, (380.0, 200.0))],
    );
    let way = road(
        2,
        &[],
        &[
            (21, (200.0, 120.0)),
            (5, (200.0, 200.0)),
            (22, (200.0, 280.0)),
        ],
    );
    let other = northward(3, 300.0);
    let features = vec![stream, way, other, ford_node(5, (200.0, 200.0))];
    let mut map = Map::new(features);
    // the corridor step moved the water 30 m north
    let lines = BTreeMap::from([("1#0".to_string(), vec![(20.0, 230.0), (380.0, 230.0)])]);
    map.net = map.net.with_lines(&lines, &BTreeMap::new());
    let found = map.crossings();
    assert_eq!(
        kinds(&found),
        [CrossingKind::Ford, CrossingKind::Bridge { added: true }]
    );
    assert!(found[0].line.starts_with("2:"));
}

#[test]
fn a_ford_of_a_way_or_of_the_waters_node_is_that_crossing_and_a_bridge_wins() {
    // the road way is tagged, the node is on neither way
    let mut map = Map::new(vec![
        eastward(WaterClass::River),
        northward(2, 200.0),
        northward(3, 300.0),
    ]);
    map.ford_ways = BTreeSet::from([2]);
    assert_eq!(
        kinds(&map.crossings()),
        [CrossingKind::Ford, CrossingKind::Bridge { added: true }]
    );
    // a ford on the water's node only, matched along the water
    let stream = water(
        1,
        WaterClass::Stream,
        &[(1, (20.0, 200.0)), (5, (200.0, 200.0)), (2, (380.0, 200.0))],
    );
    let map = Map::new(vec![
        stream,
        northward(2, 200.0),
        ford_node(5, (200.0, 200.0)),
    ]);
    assert_eq!(kinds(&map.crossings()), [CrossingKind::Ford]);
    // a bridge over the same place wins
    let bridge = road(
        2,
        &[("bridge", "yes")],
        &[(21, (200.0, 180.0)), (22, (200.0, 220.0))],
    );
    let mut map = Map::new(vec![eastward(WaterClass::River), bridge]);
    map.ford_ways = BTreeSet::from([2]);
    assert_eq!(
        kinds(&map.crossings()),
        [CrossingKind::Bridge { added: false }]
    );
    // a railway never fords
    let mut map = Map::new(vec![
        eastward(WaterClass::River),
        rail(2, false, &[(21, (200.0, 120.0)), (22, (200.0, 280.0))]),
    ]);
    map.ford_ways = BTreeSet::from([2]);
    assert_eq!(
        kinds(&map.crossings()),
        [CrossingKind::Bridge { added: true }]
    );
}

#[test]
fn a_road_node_on_the_water_is_one_crossing_and_a_dead_end_is_none() {
    // two stretches that end on the water at one node (a side road joins there)
    let map = Map::new(vec![
        eastward(WaterClass::Stream),
        road(2, &[], &[(21, (200.0, 120.0)), (5, (200.0, 200.0))]),
        road(3, &[], &[(5, (200.0, 200.0)), (22, (200.0, 280.0))]),
        road(4, &[], &[(5, (200.0, 200.0)), (23, (260.0, 260.0))]),
    ]);
    let found = map.crossings();
    assert_eq!(found.len(), 1, "{found:?}");
    // a road that stops at the water does not cross it
    let map = Map::new(vec![
        eastward(WaterClass::Stream),
        road(2, &[], &[(21, (200.0, 120.0)), (5, (200.0, 200.0))]),
    ]);
    assert_eq!(map.crossings(), []);
}

#[test]
fn a_flat_angle_gives_a_longer_span_and_is_cut_off() {
    let angled = |degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let map = Map::new(vec![
            eastward(WaterClass::Stream),
            road(
                2,
                &[],
                &[
                    (21, (200.0 - 150.0 * cos, 200.0 - 150.0 * sin)),
                    (22, (200.0 + 150.0 * cos, 200.0 + 150.0 * sin)),
                ],
            ),
        ]);
        let half = map.graph.stretches[0].family.width_m() / 2.0 + 2.0;
        let taken = map.left_out();
        let span = taken.spans["1#0"][0].clone();
        (span.to_m - span.from_m, taken.capped, half)
    };
    let (square, capped, half) = angled(90.0);
    assert!((square - 2.0 * half).abs() <= 0.6, "{square}");
    assert_eq!(capped, 0);
    let (at30, capped, _) = angled(30.0);
    assert!((at30 - 2.0 * half / 0.5).abs() <= 0.6, "{at30}");
    assert_eq!(capped, 0);
    // at 3 degrees the road runs along the stream: the span stops at the limit on each side
    let (flat, capped, _) = angled(3.0);
    assert!((flat - 2.0 * CROSSING_REACH_MAX_M).abs() <= 0.6, "{flat}");
    assert_eq!(capped, 1);
}

#[test]
fn two_roads_close_together_over_one_stream_join_their_spans() {
    let map = Map::new(vec![
        eastward(WaterClass::Stream),
        northward(2, 200.0),
        northward(3, 208.0),
    ]);
    assert_eq!(map.crossings().len(), 2);
    let taken = map.left_out();
    let spans = &taken.spans["1#0"];
    assert_eq!(spans.len(), 1, "{spans:?}");
    let half = map.graph.stretches[0].family.width_m() / 2.0 + 2.0;
    assert!((spans[0].from_m - (180.0 - half)).abs() <= 0.3);
    assert!((spans[0].to_m - (188.0 + half)).abs() <= 0.3);
}

#[test]
fn a_stream_is_open_between_two_roads_only_where_six_metres_of_it_are() {
    let spans = |second: f64| {
        let map = Map::new(vec![
            eastward(WaterClass::Stream),
            northward(2, 200.0),
            northward(3, second),
        ]);
        map.left_out().spans["1#0"].clone()
    };
    let map = Map::new(vec![eastward(WaterClass::Stream), northward(2, 200.0)]);
    let taken = map.graph.stretches[0].family.width_m() + 4.0;
    assert_eq!(spans(200.0 + taken + 5.0).len(), 1);
    let open = spans(200.0 + taken + 7.0);
    assert_eq!(open.len(), 2, "{open:?}");
    assert!((open[1].from_m - open[0].to_m - 7.0).abs() <= 0.6);
}

#[test]
fn a_road_that_zigzags_on_a_stream_leaves_water_between_its_crossings() {
    let zigzag: Vec<(i64, Pt)> = (0_i64..13)
        .map(|i| {
            let y = if i % 2 == 0 { 191.0 } else { 209.0 };
            (
                100 + i,
                (80.0 + 18.0 * f64::from(u8::try_from(i).unwrap()), y),
            )
        })
        .collect();
    let map = Map::new(vec![eastward(WaterClass::Stream), road(2, &[], &zigzag)]);
    assert!(map.crossings().len() >= 12);
    let taken = map.left_out();
    let spans = &taken.spans["1#0"];
    assert!(taken.capped > 0);
    // every crossing has its road's own part left out, and beyond the cap the stream stays between them
    for c in map.crossings() {
        assert!(
            spans
                .iter()
                .any(|s| s.from_m <= c.along_m - 2.0 && s.to_m >= c.along_m + 2.0),
            "{} {spans:?}",
            c.along_m
        );
    }
    assert!(spans.len() > 4, "{spans:?}");
}

#[test]
fn a_road_past_the_cap_of_a_chain_of_crossings_is_not_dug_through() {
    // twelve roads 11 m apart over one stream: their culverts join into one chain, longer than one span may be
    let mut features = vec![eastward(WaterClass::Stream)];
    features.extend((0_i32..12).map(|i| northward(i64::from(i) + 2, 100.0 + 11.0 * f64::from(i))));
    let map = Map::new(features);
    let taken = map.left_out();
    assert!(taken.capped > 0, "{:?}", taken.spans);
    let half = map.graph.stretches[0].family.width_m() / 2.0;
    for c in map.crossings() {
        assert!(
            taken.spans["1#0"]
                .iter()
                .any(|s| s.from_m <= c.along_m - half + 0.3 && s.to_m >= c.along_m + half - 0.3),
            "{} {:?}",
            c.along_m,
            taken.spans
        );
    }
}

#[test]
fn a_span_end_that_falls_on_the_limit_does_not_depend_on_the_last_bits() {
    // square crossings: the walk along the water reaches the limit exactly, where the maths library's last bits would
    // decide whether the last step is in
    let lengths: BTreeSet<i64> = (0..40)
        .map(|i| {
            let x = 100.1 + 3.37 * f64::from(i);
            let map = Map::new(vec![eastward(WaterClass::Stream), northward(2, x)]);
            let span = map.left_out().spans["1#0"][0].clone();
            ((span.to_m - span.from_m) * 1000.0).round() as i64
        })
        .collect();
    assert_eq!(lengths.len(), 1, "{lengths:?}");
}

#[test]
fn a_crossing_at_a_confluence_takes_every_reach_that_joins_there() {
    // two streams meet at node 5 and go on; the road crosses there
    let map = Map::new(vec![
        water(
            1,
            WaterClass::Stream,
            &[(1, (100.0, 200.0)), (5, (200.0, 200.0))],
        ),
        water(
            2,
            WaterClass::Stream,
            &[(2, (200.0, 100.0)), (5, (200.0, 200.0))],
        ),
        water(
            3,
            WaterClass::Stream,
            &[(5, (200.0, 200.0)), (3, (300.0, 200.0))],
        ),
        road(9, &[], &[(91, (150.0, 250.0)), (92, (250.0, 150.0))]),
    ]);
    let found = map.crossings();
    assert_eq!(found.len(), 1, "{found:?}");
    let taken = map.left_out();
    let ids: BTreeSet<&str> = taken.spans.keys().map(String::as_str).collect();
    assert_eq!(
        ids,
        BTreeSet::from(["1#0", "2#0", "3#0"]),
        "{:?}",
        taken.spans
    );
    // the joined reaches are taken from their end at the node as far as the rule says
    for spans in taken.spans.values() {
        assert_eq!(spans.len(), 1);
        assert!(spans[0].to_m - spans[0].from_m > 3.0, "{spans:?}");
    }
}

#[test]
fn a_very_short_reach_under_a_road_is_taken_whole() {
    let map = Map::new(vec![
        water(
            1,
            WaterClass::Stream,
            &[(1, (100.0, 200.0)), (5, (199.0, 200.0))],
        ),
        water(
            2,
            WaterClass::Stream,
            &[(5, (199.0, 200.0)), (6, (201.0, 200.0))],
        ),
        water(
            3,
            WaterClass::Stream,
            &[(6, (201.0, 200.0)), (3, (300.0, 200.0))],
        ),
        northward(9, 200.0),
    ]);
    let taken = map.left_out();
    let short = &taken.spans["2#0"];
    assert!((short[0].from_m - 0.0).abs() < 1e-9 && (short[0].to_m - 2.0).abs() < 1e-9);
    assert!(taken.spans.contains_key("1#0") && taken.spans.contains_key("3#0"));
}

#[test]
fn a_crossing_at_the_edge_of_the_map_ends_at_the_reach() {
    let map = Map::new(vec![
        water(
            1,
            WaterClass::Stream,
            &[(1, (20.0, 200.0)), (2, (400.0, 200.0))],
        ),
        northward(2, 397.0),
    ]);
    let taken = map.left_out();
    let span = &taken.spans["1#0"][0];
    assert!((span.to_m - 380.0).abs() < 1e-6, "{span:?}");
}

#[test]
fn a_turned_reach_is_measured_from_where_the_water_enters_it() {
    // drawn uphill: the ground rises to the west, so the water is turned and runs east
    let map = Map::on(
        vec![
            water(
                1,
                WaterClass::Stream,
                &[(2, (380.0, 200.0)), (1, (20.0, 200.0))],
            ),
            northward(2, 100.0),
        ],
        grid(2.0, 400.0, |x, _| 100.0 - x * 0.02),
    );
    assert!(
        (map.net.reaches[0].points[0].0 - 20.0).abs() < 1e-9,
        "not turned"
    );
    let found = map.crossings();
    assert!((found[0].along_m - 80.0).abs() < 1e-6, "{found:?}");
    let taken = map.left_out();
    let span = &taken.spans["1#0"][0];
    assert!(span.from_m < 80.0 && span.to_m > 80.0, "{span:?}");
}

#[test]
fn a_culvert_run_with_no_road_on_it_is_left_out() {
    let map = Map::new(vec![
        water(
            1,
            WaterClass::Stream,
            &[(1, (20.0, 200.0)), (5, (200.0, 200.0))],
        ),
        water_tagged(
            2,
            WaterClass::Stream,
            true,
            &[(5, (200.0, 200.0)), (6, (220.0, 200.0))],
        ),
        water(
            3,
            WaterClass::Stream,
            &[(6, (220.0, 200.0)), (3, (380.0, 200.0))],
        ),
    ]);
    let taken = map.left_out();
    assert_eq!(taken.spans.len(), 1, "{:?}", taken.spans);
    let spans = &taken.spans["2#0"];
    assert!(spans[0].from_m.abs() < 1e-9 && (spans[0].to_m - 20.0).abs() < 1e-9);
}

#[test]
fn a_culvert_leaves_the_ground_as_it_was_and_the_water_stops_at_both_sides() {
    let map = Map::new(vec![eastward(WaterClass::Stream), northward(2, 200.0)]);
    let levels = map.levels();
    let taken = map.left_out();
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &levels,
        &taken.spans,
        3.0,
        &LakePlanes::default(),
    );
    // the road's corridor keeps its ground
    for x in [194.0, 200.0, 206.0] {
        for y in [196.0, 200.0, 204.0] {
            assert!(
                (vertex(&carved.heightmap, x, y) - vertex(&map.base, x, y)).abs() < 1e-6,
                "dug at {x}, {y}"
            );
        }
    }
    // and the bed is there on both sides
    for x in [150.0, 250.0] {
        assert!(vertex(&carved.heightmap, x, 200.0) < vertex(&map.base, x, 200.0) - 0.4);
    }
    let half = map.graph.stretches[0].family.width_m() / 2.0 + 2.0;
    let surfaces = surface_objects(
        &carved.heightmap,
        &map.net,
        &levels,
        &LakePlanes::default(),
        &water_catalog(),
        7,
        &taken.spans,
    );
    let pieces: Vec<f64> = surfaces
        .objects
        .iter()
        .filter(|o| o.model.contains("stream_"))
        .map(|o| o.x)
        .collect();
    assert!(pieces.iter().any(|&x| x < 180.0) && pieces.iter().any(|&x| x > 220.0));
    // no piece has its middle inside the span; its end overshoots by a metre into the ground
    assert!(
        pieces.iter().all(|&x| (x - 200.0).abs() > half - 1.5),
        "{pieces:?}"
    );
}

#[test]
fn a_flat_crossing_holds_no_vertex_under_the_road() {
    let (sin, cos) = 20.0_f64.to_radians().sin_cos();
    let way = road(
        2,
        &[],
        &[
            (21, (200.0 - 150.0 * cos, 200.0 - 150.0 * sin)),
            (22, (200.0 + 150.0 * cos, 200.0 + 150.0 * sin)),
        ],
    );
    let map = Map::new(vec![eastward(WaterClass::Stream), way]);
    let levels = map.levels();
    let taken = map.left_out();
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &levels,
        &taken.spans,
        3.0,
        &LakePlanes::default(),
    );
    let half = map.graph.stretches[0].family.width_m() / 2.0;
    let size = map.base.size as usize;
    let mut held = 0;
    for (i, _) in carved.held.iter().enumerate().filter(|(_, h)| **h) {
        let at = |n: usize| f64::from(u32::try_from(n).unwrap()) * 2.0;
        let p = (at(i % size), at(i / size));
        // distance from the road's line through (200, 200) at 20 degrees
        let off = ((p.0 - 200.0) * sin - (p.1 - 200.0) * cos).abs();
        assert!(
            off > half,
            "a held vertex at {p:?}, {off:.1} m from the road's middle"
        );
        held += 1;
    }
    assert!(held > 0);
}

#[test]
fn a_ford_raises_the_bed_to_wading_depth_with_ramps_of_one_in_three() {
    // the ground rises away from the river, so that the banks are dug and seen
    let mut map = Map::on(
        vec![eastward(WaterClass::River), northward(2, 200.0)],
        grid(2.0, 400.0, |x, y| {
            100.0 - x * 0.001 + ((y - 200.0).abs() - 7.5).clamp(0.0, 4.0) * 0.3
        }),
    );
    map.ford_ways = BTreeSet::from([2]);
    let levels = map.levels();
    let taken = map.left_out();
    let span = taken.spans["1#0"][0].clone();
    assert_eq!(span.kind, SpanKind::Ford);
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &levels,
        &taken.spans,
        3.0,
        &LakePlanes::default(),
    );
    let channel = map.net.reaches[0].channel;
    let bank = |along: f64| levels.bank_top("1#0", along).unwrap();
    // in the ford the bed lies 0.5 m under the surface
    let surface = bank(180.0) - BANK_FREEBOARD_M;
    let got = vertex(&carved.heightmap, 200.0, 200.0);
    assert!(
        (got - (surface - 0.5)).abs() < 0.01,
        "{got} against {surface}"
    );
    // outside it the bed falls at 1:3 to the river's own depth
    let x = 2.0 * f64::midpoint(20.0, span.to_m).floor() + 2.0;
    let along = x - 20.0;
    let want = bank(along) - channel.depth_m
        + (channel.depth_m - ford_depth(channel.depth_m) - (along - span.to_m) / 3.0);
    let got = vertex(&carved.heightmap, x, 200.0);
    assert!((got - want).abs() < 0.01, "{got} against {want}");
    let got = vertex(&carved.heightmap, 260.0, 200.0);
    assert!(
        (got - (bank(240.0) - channel.depth_m)).abs() < 0.01,
        "{got}"
    );
    // the banks under the road are the road's to shape: nothing there is held, as it is away from the road
    let edge = 10.0;
    let held = |x: f64, y: f64| {
        carved.held[(y / 2.0) as usize * map.base.size as usize + (x / 2.0) as usize]
    };
    assert!(!held(200.0, 200.0 + edge) && held(150.0, 200.0 + edge));
    assert!(
        !held(200.0, 200.0),
        "the road shapes the ford's bed under itself"
    );
    assert!(
        held(188.0, 200.0),
        "beside the road the bed keeps its height"
    );
    assert!(
        (vertex(&carved.heightmap, 200.0, 200.0 + edge) - vertex(&map.base, 200.0, 200.0 + edge))
            .abs()
            < 1e-6
    );
    let surfaces = surface_objects(
        &carved.heightmap,
        &map.net,
        &levels,
        &LakePlanes::default(),
        &water_catalog(),
        7,
        &taken.spans,
    );
    assert!(
        surfaces
            .objects
            .iter()
            .any(|o| o.model.contains("river_") && (o.x - 200.0).abs() < 12.0),
        "the water goes on through the ford"
    );
    // the zone says what of the ground is the road's: wet in the bed, the banks beside it, and nothing off the road
    let zone = &taken.fords[0];
    assert!(zone.wet((200.0, 200.0)) && zone.holds((200.0, 200.0)));
    assert!(!zone.wet((200.0, 200.0 + edge)) && zone.holds((200.0, 200.0 + edge)));
    assert!(!zone.holds((230.0, 200.0)));
    let floor = zone.floor(&levels, (200.0, 200.0)).unwrap();
    assert!((floor - (surface - 0.5)).abs() < 0.01);
}

#[test]
fn a_stream_ford_keeps_its_own_depth() {
    let mut map = Map::new(vec![eastward(WaterClass::Stream), northward(2, 200.0)]);
    map.ford_ways = BTreeSet::from([2]);
    let levels = map.levels();
    let taken = map.left_out();
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &levels,
        &taken.spans,
        3.0,
        &LakePlanes::default(),
    );
    let depth = map.net.reaches[0].channel.depth_m;
    let got = vertex(&carved.heightmap, 200.0, 200.0);
    assert!((got - (levels.bank_top("1#0", 180.0).unwrap() - depth)).abs() < 0.01);
    assert!((ford_depth(depth) - depth).abs() < 1e-9);
}

#[test]
fn a_closed_bridge_wins_over_a_ford_and_a_cut_road_is_no_bridge() {
    use naves_core::bridgekind::BridgeKind;
    let bridge = road(
        2,
        &[("bridge", "yes")],
        &[(21, (200.0, 180.0)), (22, (200.0, 220.0))],
    );
    let mut map = Map::new(vec![eastward(WaterClass::River), bridge]);
    for stretch in &mut map.graph.stretches {
        // as the bridge fit leaves a bridge it builds as a fill: no bridge of the graph, but its kind
        stretch.bridge = false;
        stretch.bridge_kind = Some(BridgeKind::Fill);
    }
    map.ford_ways = BTreeSet::from([2]);
    assert_eq!(kinds(&map.crossings()), [CrossingKind::Culvert]);
    // a plain road cut at a levelled junction carries the piece's id, and is no bridge
    let mut map = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    for stretch in &mut map.graph.stretches {
        stretch.id.push_str("/level1");
    }
    assert_eq!(
        kinds(&map.crossings()),
        [CrossingKind::Bridge { added: true }]
    );
}

#[test]
fn a_road_over_a_culvert_run_of_a_river_is_a_culvert() {
    let culverted = water_tagged(
        1,
        WaterClass::River,
        true,
        &[(1, (20.0, 200.0)), (2, (380.0, 200.0))],
    );
    let map = Map::new(vec![culverted, northward(2, 200.0)]);
    assert_eq!(kinds(&map.crossings()), [CrossingKind::Culvert]);
}

#[test]
fn a_railway_over_the_waters_ford_node_gets_its_bridge() {
    let stream = water(
        1,
        WaterClass::River,
        &[(1, (20.0, 200.0)), (5, (200.0, 200.0)), (2, (380.0, 200.0))],
    );
    let map = Map::new(vec![
        stream,
        rail(2, false, &[(21, (200.0, 120.0)), (22, (200.0, 280.0))]),
        ford_node(5, (200.0, 200.0)),
    ]);
    assert_eq!(
        kinds(&map.crossings()),
        [CrossingKind::Bridge { added: true }]
    );
}

#[test]
fn a_crossing_bridged_later_takes_no_span() {
    let map = Map::new(vec![eastward(WaterClass::Stream), northward(2, 200.0)]);
    let left = map.left_out_but(&|_| true);
    assert_eq!(left.spans, Spans::new());
}

#[test]
fn the_bed_beside_a_culvert_is_never_dug_out_of_all_proportion() {
    // the centre line of a reach is dug from the corners of its cell, and the corners under the road are not the
    // water's: what is left may carry a very small share of the reading, which must not dig it away
    let depth = naves_core::corridor::Channel::of(WaterClass::Stream, None).depth_m;
    let mut worst = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for cell in [2.0, 4.0, 5.0] {
        for degrees in [3.0_f64, 4.0, 6.0, 8.0, 10.0, 15.0, 30.0, 45.0, 60.0, 90.0] {
            for shift in [0.0, 0.3, 0.7, 1.1, 1.6, 2.3, 3.1] {
                let (sin, cos) = degrees.to_radians().sin_cos();
                let at = (200.0 + shift, 200.0 + shift / 2.0);
                let way = road(
                    2,
                    &[],
                    &[
                        (21, (at.0 - 150.0 * cos, at.1 - 150.0 * sin)),
                        (22, (at.0 + 150.0 * cos, at.1 + 150.0 * sin)),
                    ],
                );
                let stream = water(
                    1,
                    WaterClass::Stream,
                    &[(1, (20.0, 199.0 + shift)), (2, (380.0, 201.0))],
                );
                let ground = grid(cell, 400.0, |x, _| 100.0 - x * 0.001);
                let map = Map::on(vec![stream, way], ground);
                let levels = map.levels();
                let (carved, _) = carve(
                    &map.base,
                    &map.net,
                    &levels,
                    &map.left_out().spans,
                    3.0,
                    &LakePlanes::default(),
                );
                let deepest = map
                    .base
                    .h
                    .iter()
                    .zip(&carved.heightmap.h)
                    .map(|(was, is)| f64::from(was - is))
                    .fold(0.0, f64::max);
                if deepest > worst.0 {
                    worst = (deepest, cell, degrees, shift);
                }
            }
        }
    }
    assert!(
        // the stream lies in the ground, and one vertex beside its line may go 0.4 m deeper to bring the line down
        worst.0 <= depth + STREAM_SUNK_M + 0.4 + 0.05,
        "dug {:.1} m on {} m cells at {} degrees, shift {}",
        worst.0,
        worst.1,
        worst.2,
        worst.3
    );
}

#[test]
fn a_road_beside_the_water_that_shares_a_node_with_the_crossing_one_is_no_part_of_the_culvert() {
    // the second road leaves the crossing one 4 m beside the stream and runs along it
    let crossing = road(
        2,
        &[],
        &[
            (21, (200.0, 120.0)),
            (5, (200.0, 204.0)),
            (22, (200.0, 280.0)),
        ],
    );
    let beside = road(3, &[], &[(5, (200.0, 204.0)), (31, (280.0, 204.0))]);
    let map = Map::new(vec![eastward(WaterClass::Stream), crossing, beside]);
    let spans = map.left_out().spans.remove("1#0").unwrap();
    assert!(
        spans[0].to_m - spans[0].from_m < 15.0,
        "the span runs along the road beside the water: {spans:?}"
    );
    let levels = map.levels();
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &levels,
        &map.left_out().spans,
        3.0,
        &LakePlanes::default(),
    );
    assert!(vertex(&carved.heightmap, 226.0, 200.0) < vertex(&map.base, 226.0, 200.0) - 0.4);
}

#[test]
fn a_road_cut_next_to_the_water_keeps_the_span_of_the_whole_road() {
    let whole = Map::new(vec![eastward(WaterClass::Stream), northward(2, 200.0)]);
    let south = road(2, &[], &[(20, (200.0, 120.0)), (5, (200.0, 201.0))]);
    let north = road(3, &[], &[(5, (200.0, 201.0)), (31, (200.0, 280.0))]);
    let cut = Map::new(vec![eastward(WaterClass::Stream), south, north]);
    let span = |map: &Map| {
        let spans = map.left_out().spans.remove("1#0").unwrap();
        assert_eq!(spans.len(), 1, "{spans:?}");
        (spans[0].from_m, spans[0].to_m)
    };
    let (want, got) = (span(&whole), span(&cut));
    assert!(
        (want.0 - got.0).abs() < 0.5 && (want.1 - got.1).abs() < 0.5,
        "{got:?}, not {want:?}"
    );
}

#[test]
fn beyond_two_cells_of_a_span_only_the_ground_under_the_road_is_kept() {
    // the road crosses the stream and turns to run 8 m beside it: past the span only its own width is held
    let way = road(
        2,
        &[],
        &[
            (21, (200.0, 120.0)),
            (22, (200.0, 208.0)),
            (23, (280.0, 208.0)),
        ],
    );
    let base = grid(4.0, 400.0, |x, _| 100.0 - x * 0.001);
    let map = Map::on(vec![eastward(WaterClass::Stream), way], base);
    let taken = map.left_out();
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &map.levels(),
        &taken.spans,
        3.0,
        &LakePlanes::default(),
    );
    assert!(
        vertex(&carved.heightmap, 228.0, 200.0) < vertex(&map.base, 228.0, 200.0) - 0.4,
        "the stream is not dug 8 m beside the road: {:?}",
        taken.spans
    );
}

#[test]
fn a_road_that_goes_on_in_another_way_counts_although_it_bends_there() {
    // no junction: the second way is the same road, and its footprint beside the crossing keeps its ground
    let south = road(2, &[], &[(20, (200.0, 120.0)), (5, (200.0, 202.0))]);
    let east = road(3, &[], &[(5, (200.0, 202.0)), (31, (280.0, 202.0))]);
    let map = Map::new(vec![eastward(WaterClass::Stream), south, east]);
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &map.levels(),
        &map.left_out().spans,
        3.0,
        &LakePlanes::default(),
    );
    assert!(
        (vertex(&carved.heightmap, 206.0, 200.0) - vertex(&map.base, 206.0, 200.0)).abs() < 1e-6
    );
}

#[test]
fn a_stream_beside_another_one_is_not_dug_into_its_culvert() {
    // the second stream runs 1 m north of the first, and no road crosses it: the road ends between them
    let first = eastward(WaterClass::Stream);
    let second = water(
        3,
        WaterClass::Stream,
        &[(31, (60.0, 201.0)), (32, (340.0, 201.0))],
    );
    let way = road(2, &[], &[(20, (200.0, 120.0)), (21, (200.0, 200.5))]);
    let map = Map::new(vec![first, second, way]);
    let taken = map.left_out();
    assert_eq!(taken.spans.len(), 1, "{:?}", taken.spans);
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &map.levels(),
        &taken.spans,
        3.0,
        &LakePlanes::default(),
    );
    assert!(
        (vertex(&carved.heightmap, 200.0, 200.0) - vertex(&map.base, 200.0, 200.0)).abs() < 1e-6
    );
}

#[test]
fn a_culvert_inside_the_bed_of_a_river_leaves_no_ridge_there() {
    // a stream ends in the river, and a road crosses it just before its mouth, inside the river's bed
    let river = water(
        1,
        WaterClass::River,
        &[
            (1, (20.0, 200.0)),
            (100, (200.0, 200.0)),
            (2, (380.0, 200.0)),
        ],
    );
    let stream = water(
        3,
        WaterClass::Stream,
        &[(31, (200.0, 280.0)), (100, (200.0, 200.0))],
    );
    let way = road(2, &[], &[(20, (190.0, 212.0)), (21, (210.0, 212.0))]);
    let map = Map::new(vec![river, stream, way]);
    let taken = map.left_out();
    assert!(taken.spans.keys().eq(["3#0"]), "{:?}", taken.spans);
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &map.levels(),
        &taken.spans,
        3.0,
        &LakePlanes::default(),
    );
    // the river's bed is as deep on the stream's line as beside it
    let (on, beside) = (
        vertex(&carved.heightmap, 200.0, 206.0),
        vertex(&carved.heightmap, 150.0, 206.0),
    );
    assert!(on < beside + 0.2, "{on} against {beside}");
}

/// A stream under no road that goes on in a `tunnel=culvert` way of its own from x = 200 to x = 230, with the ground from
/// there on `drop_m` lower, and `beside` further waters. The findings of water standing open at an end.
fn node_faces(drop_m: f32, beside: Vec<Feature>) -> Vec<Violation> {
    let first = water(
        1,
        WaterClass::Stream,
        &[(1, (20.0, 200.0)), (2, (200.0, 200.0))],
    );
    node_faces_of(first, drop_m, beside)
}

/// [`node_faces`] with `first` as the stream that ends at the culvert's node (200, 200).
fn node_faces_of(first: Feature, drop_m: f32, beside: Vec<Feature>) -> Vec<Violation> {
    let mut features = vec![
        first,
        water_tagged(
            2,
            WaterClass::Stream,
            true,
            &[(2, (200.0, 200.0)), (3, (230.0, 200.0))],
        ),
        water(
            3,
            WaterClass::Stream,
            &[(3, (230.0, 200.0)), (4, (380.0, 200.0))],
        ),
    ];
    features.extend(beside);
    let map = Map::new(features);
    let spans = map.left_out().spans;
    let mut ground = map.base.clone();
    let size = ground.size as usize;
    for (i, h) in ground.h.iter_mut().enumerate() {
        let x = f64::from(u32::try_from(i % size).unwrap()) * 2.0;
        // the vertices on the line of the first stream only
        if i / size == 100 && (202.0..=228.0).contains(&x) {
            *h -= drop_m;
        }
    }
    surface_objects(
        &ground,
        &map.net,
        &map.levels(),
        &LakePlanes::default(),
        &water_catalog(),
        7,
        &spans,
    )
    .findings
    .into_iter()
    .filter(|v| v.rule == Rule::WaterLeak && v.message.contains("ends in the air"))
    .collect()
}

#[test]
fn water_that_ends_at_the_node_of_a_culvert_way_is_told() {
    let found = node_faces(3.0, Vec::new());
    assert!(
        found
            .iter()
            .any(|v| v.message.contains("1#0") && (195.0..=215.0).contains(&v.at.0)),
        "{found:?}"
    );
}

#[test]
fn an_end_at_a_node_that_lies_in_the_ground_is_not_told() {
    assert_eq!(node_faces(0.0, Vec::new()), []);
}

#[test]
fn an_end_under_the_sheet_of_another_water_is_not_told() {
    // a second stream 1 m beside the first runs past the culvert and covers the end of its sheet
    let past = water(
        9,
        WaterClass::Stream,
        &[(91, (60.0, 201.5)), (92, (340.0, 201.5))],
    );
    let found = node_faces(2.0, vec![past]);
    assert!(
        !found.iter().any(|v| v.message.contains("1#0")),
        "{found:?}"
    );
}

#[test]
fn an_end_under_another_stretch_of_its_own_water_is_not_told() {
    // the stream runs past the place where it ends, turns and comes back to the culvert
    let first = water(
        1,
        WaterClass::Stream,
        &[
            (11, (60.0, 201.5)),
            (12, (300.0, 201.5)),
            (13, (300.0, 240.0)),
            (14, (170.0, 240.0)),
            (15, (170.0, 200.0)),
            (2, (200.0, 200.0)),
        ],
    );
    let found = node_faces_of(first, 2.0, Vec::new());
    assert!(
        !found.iter().any(|v| v.message.contains("1#0")),
        "{found:?}"
    );
}

#[test]
fn the_finding_counts_the_open_ends_of_the_reach() {
    // the culvert of a road: the stream ends over the hollow on both sides
    let found = faces(2.0);
    assert!(found[0].message.contains("2 ends"), "{found:?}");
}

/// The findings of water standing open at a span's end: the stream of [`eastward`] under a road, its ground over the
/// whole culvert `drop_m` lower.
fn faces(drop_m: f32) -> Vec<Violation> {
    let map = Map::new(vec![eastward(WaterClass::Stream), northward(2, 200.0)]);
    let spans = map.left_out().spans;
    let span = spans["1#0"][0].clone();
    let mut ground = map.base.clone();
    let size = ground.size as usize;
    for (i, h) in ground.h.iter_mut().enumerate() {
        let x = f64::from(u32::try_from(i % size).unwrap()) * 2.0;
        if x >= 20.0 + span.from_m && x <= 20.0 + span.to_m {
            *h -= drop_m;
        }
    }
    surface_objects(
        &ground,
        &map.net,
        &map.levels(),
        &LakePlanes::default(),
        &water_catalog(),
        7,
        &spans,
    )
    .findings
    .into_iter()
    .filter(|v| v.rule == Rule::WaterLeak && v.message.contains("ends in the air"))
    .collect()
}

#[test]
fn water_that_ends_over_ground_below_it_is_told_with_its_place() {
    let found = faces(2.0);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!((192.0..=208.0).contains(&found[0].at.0), "{found:?}");
    assert!(found[0].message.contains("1#0"), "{found:?}");
}

#[test]
fn water_that_ends_in_its_ground_is_no_finding() {
    assert_eq!(faces(0.0), []);
}

/// The rail bridges [`added_bridges`] plans for the map's crossings with the synthetic catalog.
fn bridged(map: &Map, catalog: &PieceCatalog) -> Added {
    added_bridges(&map.crossings(), &map.net, &map.rails, catalog)
}

fn height(map: &Map, p: Pt) -> f64 {
    f64::from(map.base.sample(p.0, p.1).height)
}

/// What [`road_cuts`] finds on the map.
fn cuts(map: &Map) -> RoadCuts {
    road_cuts(
        &map.crossings(),
        &map.net,
        &map.levels(),
        &map.graph,
        &|p| height(map, p),
        f64::from(map.base.cell_m),
    )
}

fn total(spans: &[BridgeSpan]) -> f64 {
    spans.iter().map(|s| s.to_m - s.from_m).sum()
}

#[test]
fn a_road_is_cut_from_bank_to_bank_for_its_bridge() {
    // the road crosses at y = 200, 80 m from its start, at right angles
    let map = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    let found = cuts(&map);
    assert!(found.refused.is_empty(), "{found:?}");
    assert_eq!(
        (found.spans.len(), found.planned.len()),
        (1, 1),
        "{found:?}"
    );
    let span = &found.spans[0];
    let top = map.net.reaches[0].channel.top_m();
    assert!(
        span.to_m - span.from_m >= top - 1e-6 && span.to_m - span.from_m <= top + 3.0,
        "{span:?} {top}"
    );
    assert!(
        (f64::midpoint(span.from_m, span.to_m) - 80.0).abs() < 2.0,
        "{span:?}"
    );
}

#[test]
fn a_flat_crossing_needs_a_longer_cut() {
    let flat = road(2, &[], &[(20, (100.0, 172.0)), (21, (300.0, 228.0))]);
    let map = Map::new(vec![eastward(WaterClass::River), flat]);
    let found = cuts(&map);
    let sin = map.crossings()[0].angle_deg.to_radians().sin();
    let need = map.net.reaches[0].channel.top_m() / sin;
    assert!(total(&found.spans) >= need - 1e-6, "{found:?} {need}");
    assert!(total(&found.spans) > 50.0, "{found:?}");
}

#[test]
fn a_road_through_a_deep_cut_is_cut_as_far_as_the_ground_is_taken() {
    // the road runs along a ridge 8 m high that the river cuts through
    let ridge = grid(2.0, 400.0, |x, _| {
        100.0 - x * 0.001 + if (x - 200.0).abs() < 30.0 { 8.0 } else { 0.0 }
    });
    let map = Map::on(
        vec![eastward(WaterClass::River), northward(2, 200.0)],
        ridge,
    );
    let found = cuts(&map);
    assert!(found.refused.is_empty(), "{found:?}");
    let span = &found.spans[0];
    let top = map.net.reaches[0].channel.top_m();
    assert!(span.to_m - span.from_m > top + 8.0, "{span:?} {top}");
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &map.levels(),
        &Spans::new(),
        3.0,
        &LakePlanes::default(),
    );
    let taken = |along: f64| {
        let y = f64::midpoint(120.0, along).round() * 2.0;
        vertex(&map.base, 200.0, y) - vertex(&carved.heightmap, 200.0, y)
    };
    // nothing to speak of is missing where the bridge ends, and ground is missing just inside it
    for (end, inwards) in [(span.from_m, 4.0), (span.to_m, -4.0)] {
        assert!(taken(end - inwards / 2.0) < 1.0, "{end}: {}", taken(end));
        assert!(
            taken(end + inwards) > 0.5,
            "{end}: {}",
            taken(end + inwards)
        );
    }
}

#[test]
fn a_cut_does_not_follow_a_road_that_runs_beside_the_water() {
    // the road crosses the river and turns to run beside it, 18 m off, under a bank that the carve takes all along
    let bank = grid(2.0, 400.0, |x, y| {
        100.0 - x * 0.001 + if y > 208.0 { 10.0 } else { 0.0 }
    });
    let turning = road(
        2,
        &[],
        &[
            (20, (200.0, 120.0)),
            (21, (200.0, 218.0)),
            (22, (380.0, 218.0)),
        ],
    );
    let map = Map::on(vec![eastward(WaterClass::River), turning], bank);
    let found = cuts(&map);
    assert!(found.refused.is_empty(), "{found:?}");
    let length = total(&found.spans);
    let top = map.net.reaches[0].channel.top_m();
    assert!(length >= top && length < top + 20.0, "{length} {top}");
}

#[test]
fn a_cut_goes_on_into_the_road_that_continues_it() {
    // the road is two ways that meet 4 m beside the river's middle
    let south = road(2, &[], &[(20, (200.0, 120.0)), (22, (200.0, 204.0))]);
    let north = road(
        3,
        &[("highway", "tertiary")],
        &[(22, (200.0, 204.0)), (21, (200.0, 280.0))],
    );
    let map = Map::new(vec![eastward(WaterClass::River), south, north]);
    let found = cuts(&map);
    assert!(found.refused.is_empty(), "{found:?}");
    assert_eq!(found.spans.len(), 2, "{found:?}");
    let top = map.net.reaches[0].channel.top_m();
    assert!(total(&found.spans) >= top - 1e-6, "{found:?} {top}");
}

#[test]
fn a_cut_that_a_junction_or_the_end_of_the_road_stands_in_is_refused_with_the_reason() {
    let river = || eastward(WaterClass::River);
    // the road ends 5 m past the river
    let short = road(2, &[], &[(20, (200.0, 120.0)), (21, (200.0, 205.0))]);
    // a junction 10 m beside the river
    let through = road(
        2,
        &[],
        &[
            (20, (200.0, 120.0)),
            (22, (200.0, 204.0)),
            (21, (200.0, 280.0)),
        ],
    );
    let side = road(3, &[], &[(22, (200.0, 204.0)), (23, (300.0, 250.0))]);
    for (features, why) in [
        (vec![river(), short], "dead end"),
        (vec![river(), through, side], "junction"),
    ] {
        let found = cuts(&Map::new(features));
        assert!(
            found.spans.is_empty() && found.planned.is_empty(),
            "{found:?}"
        );
        assert!(found.refused[0].why.contains(why), "{found:?}");
    }
}

#[test]
fn a_rail_over_a_river_gets_a_span_on_the_rails() {
    let track = rail(2, false, &[(21, (200.0, 100.0)), (22, (200.0, 300.0))]);
    let map = Map::new(vec![eastward(WaterClass::River), track]);
    let found = bridged(&map, &water_catalog());
    assert!(found.refused.is_empty(), "{found:?}");
    let span = &found.rails[0].span;
    assert!(
        span.to_m - span.from_m >= map.net.reaches[0].channel.top_m(),
        "{span:?}"
    );
    assert!(span.from_m < 100.0 && span.to_m > 100.0, "{span:?}");
}

/// Whether no two stretches of `graph` have one id.
fn unique(graph: &RoadGraph) -> bool {
    let ids: BTreeSet<&str> = graph.stretches.iter().map(|s| s.id.as_str()).collect();
    ids.len() == graph.stretches.len()
}

#[test]
fn a_road_is_cut_once_for_its_river_its_dips_and_its_railway() {
    // the road crosses the river 80 m from its start and is one stretch
    let map = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    let found = cuts(&map);
    let river = &found.spans[0];
    let span = |from_m: f64, to_m: f64| BridgeSpan {
        stretch: 0,
        from_m,
        to_m,
    };
    let dip = span(10.0, 35.0);
    // a railway beside the river: what its bridge leaves to the river's is too short for a road
    let beside = span(river.to_m + 4.0, river.to_m + 30.0);
    let made = cut_roads(
        &map.graph,
        &found,
        std::slice::from_ref(&dip),
        std::slice::from_ref(&beside),
    );
    assert_eq!(made.dropped.len(), 0);
    assert!(unique(&made.cut.graph), "{:?}", made.cut.graph.stretches);
    assert_eq!(
        (made.cut.over_water.len(), made.cut.dry.len()),
        (1, 1),
        "{:?}",
        made.cut
    );
    let over = made
        .cut
        .graph
        .stretches
        .iter()
        .find(|s| made.cut.over_water.contains(&s.id))
        .unwrap();
    let length = polyline_length(&over.points);
    assert!(
        (length - (beside.to_m - river.from_m)).abs() < 1e-6,
        "{length}"
    );
}

#[test]
fn over_a_river_without_a_bridge_a_dip_falls_and_a_bridge_over_a_railway_stays() {
    let map = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    let found = RoadCuts {
        refused: vec![Refused {
            crossing: map.crossings()[0].clone(),
            why: "none".to_string(),
        }],
        ..RoadCuts::default()
    };
    let over = BridgeSpan {
        stretch: 0,
        from_m: 70.0,
        to_m: 95.0,
    };
    let made = cut_roads(&map.graph, &found, std::slice::from_ref(&over), &[]);
    assert_eq!(made.dropped, [0]);
    assert!(made.cut.graph.stretches.iter().all(|s| !s.bridge));
    let made = cut_roads(&map.graph, &found, &[], std::slice::from_ref(&over));
    assert!(made.cut.graph.stretches.iter().any(|s| s.bridge));
}

#[test]
fn a_river_cut_goes_across_a_bend_at_a_node() {
    // two ways meet 2 m beside the river's middle and turn by 27 degrees there
    let south = road(2, &[], &[(20, (200.0, 120.0)), (22, (200.0, 202.0))]);
    let north = road(
        3,
        &[("highway", "tertiary")],
        &[(22, (200.0, 202.0)), (21, (240.0, 280.0))],
    );
    let map = Map::new(vec![eastward(WaterClass::River), south, north]);
    let made = cut_roads(&map.graph, &cuts(&map), &[], &[]);
    let bridges: Vec<_> = made
        .cut
        .graph
        .stretches
        .iter()
        .filter(|s| s.bridge)
        .collect();
    assert_eq!(bridges.len(), 2, "{bridges:?}");
    let (a, b) = (bridges[0], bridges[1]);
    assert!(
        [a.start, a.end]
            .iter()
            .any(|n| *n == b.start || *n == b.end),
        "{bridges:?}"
    );
}

#[test]
fn a_road_left_of_an_embankment_that_is_cut_stays_one() {
    let map = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    let mut graph = map.graph.clone();
    graph.stretches[0].bridge_kind = Some(BridgeKind::Embankment);
    let made = cut_roads(&graph, &cuts(&map), &[], &[]);
    let roads: Vec<_> = made
        .cut
        .graph
        .stretches
        .iter()
        .filter(|s| !s.bridge)
        .collect();
    assert_eq!(roads.len(), 2);
    assert!(
        roads
            .iter()
            .all(|s| s.bridge_kind == Some(BridgeKind::Embankment)),
        "{roads:?}"
    );
    let ids: Vec<String> = roads.iter().map(|s| s.id.clone()).collect();
    assert_eq!(made.cut.roads[&graph.stretches[0].id], ids);
}

#[test]
fn a_flat_crossing_that_leaves_the_water_is_cut_no_further_than_the_channel() {
    // the road crosses at a shallow angle and turns away at once
    let turning = road(
        2,
        &[],
        &[
            (20, (120.0, 160.0)),
            (22, (190.0, 198.0)),
            (23, (210.0, 202.0)),
            (21, (215.0, 290.0)),
        ],
    );
    let map = Map::new(vec![eastward(WaterClass::River), turning]);
    let found = cuts(&map);
    let top = map.net.reaches[0].channel.top_m();
    let sin = map.crossings()[0].angle_deg.to_radians().sin();
    assert!(found.refused.is_empty(), "{found:?}");
    assert!(total(&found.spans) < top / sin - 10.0, "{found:?} {sin}");
}

#[test]
fn rail_spans_that_one_span_meets_become_one() {
    let track = rail(2, false, &[(21, (200.0, 20.0)), (22, (200.0, 380.0))]);
    let map = Map::new(vec![eastward(WaterClass::River), track]);
    let span = |from_m: f64, to_m: f64| BridgeSpan {
        stretch: 0,
        from_m,
        to_m,
    };
    let planned: Vec<Planned> = [span(150.0, 175.0), span(200.0, 225.0)]
        .into_iter()
        .map(|span| Planned {
            crossing: map.crossings()[0].clone(),
            span,
        })
        .collect();
    let joined = join_rail_spans(
        &planned,
        vec![span(170.0, 205.0)],
        &map.rails,
        &water_catalog(),
    );
    assert_eq!(joined.len(), 1, "{joined:?}");
    assert!(
        joined[0].from_m <= 150.0 && joined[0].to_m >= 225.0,
        "{joined:?}"
    );
}

#[test]
fn only_a_deck_of_its_own_line_over_the_whole_bed_covers_a_crossing() {
    let map = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    let crossing = map.crossings()[0].clone();
    let line = &map.graph.stretches[0].points;
    let id = map.graph.stretches[0].id.clone();
    let deck = |stretch: &str, x: f64, from: f64, to: f64| Deck {
        stretch: stretch.to_string(),
        a: (x, from),
        b: (x, to),
        width: 6.0,
    };
    let covered = |decks: &[Deck], joined: &[Vec<String>]| {
        crossing_covered(&crossing, line, &map.net, 2.0, decks, joined, &[])
    };
    let own = format!("{id}/bridge0");
    assert!(covered(&[deck(&own, 200.0, 185.0, 215.0)], &[]));
    // one that ends in the bed
    assert!(!covered(&[deck(&own, 200.0, 185.0, 201.0)], &[]));
    // the deck of another road 2 m beside it
    assert!(!covered(&[deck("9:1-2", 202.0, 185.0, 215.0)], &[]));
    // a bridge that grew from the stretch the road goes on in
    let beyond = deck("9:1-2/bridge0", 200.0, 185.0, 215.0);
    assert!(crossing_covered(
        &crossing,
        line,
        &map.net,
        2.0,
        &[beyond],
        &[],
        &["9:1-2".to_string()]
    ));
    // a bridge joined of this road and another is this road's too
    let group = vec![own.clone(), "9:1-2/bridge0".to_string()];
    assert!(covered(
        &[deck("9:1-2/bridge0", 200.0, 185.0, 215.0)],
        std::slice::from_ref(&group)
    ));
}

#[test]
fn the_models_over_water_are_chosen_for_the_carved_ground() {
    let map = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    let levels = map.levels();
    let over = OverWater::new(&map.base, &map.net, &levels, 3.0, &LakePlanes::default());
    let middle = (200.0, 200.0);
    assert!(
        over.ground(middle) < height(&map, middle) - 1.0,
        "{} {}",
        over.ground(middle),
        height(&map, middle)
    );
}

#[test]
fn a_model_is_held_against_the_ground_under_its_edges_too() {
    // the ground has room under the road's middle and stands high 2 m beside it
    let sides = |p: Pt| {
        if (p.0 - 200.0).abs() > 2.0 {
            10.0
        } else {
            -2.0
        }
    };
    let (osm, added) = chosen_beside("residential", 0.0, true, sloped(), &sides);
    assert_ne!(
        added.kind.to_string(),
        osm.to_string(),
        "{:?}",
        added.fallback
    );
    assert!(
        added
            .fallback
            .iter()
            .any(|f| matches!(f, Fallback::ModelTooDeep { .. })),
        "{:?}",
        added.fallback
    );
}

#[test]
fn a_bridge_over_water_with_a_deck_of_unknown_thickness_is_named() {
    let way = road(
        2,
        &[("bridge", "yes")],
        &[(20, (200.0, 160.0)), (21, (200.0, 240.0))],
    );
    let map = Map::new(vec![eastward(WaterClass::River), way]);
    let levels = map.levels();
    let water = Water::of(&map.net, &levels);
    assert_eq!(under_bridges(&map.graph, &water, &|_| None).len(), 0);
    let named = unknown_decks(&map.graph, &water, &|_| None);
    assert_eq!(named.len(), 1, "{named:?}");
    assert_eq!(unknown_decks(&map.graph, &water, &|_| Some(1.5)).len(), 0);
}

#[test]
fn the_water_under_an_open_bridge_is_read_and_a_closed_one_has_none() {
    let way = road(
        2,
        &[("bridge", "yes")],
        &[(20, (200.0, 160.0)), (21, (200.0, 240.0))],
    );
    let map = Map::new(vec![eastward(WaterClass::River), way]);
    let levels = map.levels();
    let water = Water::of(&map.net, &levels);
    let found = under_bridges(&map.graph, &water, &|_| Some(1.5));
    assert!(!found.is_empty(), "no water under the bridge");
    let top = map.net.reaches[0].channel.top_m() / 2.0;
    let surface = water.surface_over((200.0, 200.0)).unwrap();
    for station in &found {
        assert!((station.at.1 - 200.0).abs() < top, "{station:?}");
        assert!((station.surface - surface).abs() < 0.01 && (station.thickness - 1.5).abs() < 1e-9);
    }
    // the sheet is wider than the bed
    let ys: Vec<f64> = found.iter().map(|s| s.at.1).collect();
    let across =
        ys.iter().copied().fold(f64::MIN, f64::max) - ys.iter().copied().fold(f64::MAX, f64::min);
    assert!(across > map.net.reaches[0].channel.bed_m, "{across}");
    let mut closed = map.graph.clone();
    closed.stretches[0].bridge_kind = Some(naves_core::bridgekind::BridgeKind::Fill);
    let under = under_bridges(&closed, &water, &|_| Some(1.5));
    assert!(under.is_empty(), "{under:?}");
}

#[test]
fn a_causeway_in_a_bed_leaves_no_ridge_beside_it_and_no_bed_under_the_road() {
    // a river 30 m wide, and a road over it that gets no bridge: it ends right behind the bank
    let river = water(
        1,
        WaterClass::River,
        &[(1, (20.0, 200.0)), (2, (380.0, 200.0))],
    );
    let way = road(2, &[], &[(20, (200.0, 140.0)), (21, (200.0, 222.0))]);
    let mut map = Map::new(vec![river, way]);
    map.net.reaches[0].channel = naves_core::corridor::Channel::of(WaterClass::River, Some(30.0));
    let levels = map.levels();
    let taken = map.left_out();
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &levels,
        &taken.spans,
        3.0,
        &LakePlanes::default(),
    );
    for y in [192.0, 200.0, 208.0] {
        assert!(
            (vertex(&carved.heightmap, 200.0, y) - vertex(&map.base, 200.0, y)).abs() < 1e-6,
            "dug under the road at y = {y}"
        );
        // the bed is as deep just beyond the causeway as far from it
        let (near, far) = (
            vertex(&carved.heightmap, 216.0, y),
            vertex(&carved.heightmap, 150.0, y),
        );
        assert!(near < far + 0.2, "a wall at y = {y}: {near} against {far}");
    }
}

#[test]
fn a_spanning_bridge_is_fitted_as_wide_as_its_stretch_whatever_lies_under_it() {
    // no water line is given to the fit: what has to be spanned is the whole of the stretch that was cut
    let map = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    let cut = with_bridge_spans(&map.graph, &cuts(&map).spans);
    let spanned: BTreeSet<String> = cut
        .stretches
        .iter()
        .filter(|s| s.bridge)
        .map(|s| s.id.clone())
        .collect();
    let seen = RefCell::new(Vec::new());
    let catalog = water_catalog();
    let _ = fit_spanning_bridges(
        &cut,
        &|site| {
            seen.borrow_mut()
                .push((site.length, site.crossings.clone()));
            choose(&catalog, site)
        },
        &|p| height(&map, p),
        &BridgeWater {
            lines: &[],
            in_water: &|_| false,
            upper: &[],
        },
        &[],
        &map.rails,
        &spanned,
        &BTreeSet::new(),
    );
    let seen = seen.into_inner();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].1, [(0.0, seen[0].0)], "{seen:?}");
}

/// The model each of the two choices gives the cut of a road over a river on `ground`: the one of an
/// OpenStreetMap bridge and the one of a bridge Náves adds.
fn chosen(highway: &str, dx: f64, added: bool, ground: Heightmap) -> (BridgeKind, Choice) {
    chosen_beside(highway, dx, added, ground, &|_| 0.0)
}

/// [`chosen`] with `beside` added to the ground the added bridge's models are held against.
fn chosen_beside(
    highway: &str,
    dx: f64,
    added: bool,
    ground: Heightmap,
    beside: &dyn Fn(Pt) -> f64,
) -> (BridgeKind, Choice) {
    let map = Map::on(
        vec![
            eastward(WaterClass::River),
            feature(
                2,
                classify_tags(&tags(&[("highway", highway)])).unwrap(),
                &[(20, (200.0 - dx, 120.0)), (21, (200.0 + dx, 280.0))],
            ),
        ],
        ground,
    );
    let cut = with_bridge_spans(&map.graph, &cuts(&map).spans);
    let spanned: BTreeSet<String> = cut
        .stretches
        .iter()
        .filter(|s| s.bridge)
        .map(|s| s.id.clone())
        .collect();
    let catalog = water_catalog();
    let levels = map.levels();
    let water = Water::of(&map.net, &levels);
    let (carved, _) = carve(
        &map.base,
        &map.net,
        &levels,
        &Spans::new(),
        3.0,
        &LakePlanes::default(),
    );
    let seen = RefCell::new(Vec::new());
    let _ = fit_spanning_bridges(
        &cut,
        &|site| {
            let choice = choose_over_water(
                &catalog,
                site,
                &|p| f64::from(carved.heightmap.sample(p.0, p.1).height) + beside(p),
                &|p| water.surface_over(p),
                f64::from(map.base.cell_m),
            );
            seen.borrow_mut()
                .push((choose(&catalog, site).kind, choice.clone()));
            choice
        },
        &|p| height(&map, p),
        &BridgeWater {
            lines: &[],
            in_water: &|_| false,
            upper: &[],
        },
        &[],
        &map.rails,
        &if added { spanned } else { BTreeSet::new() },
        &BTreeSet::new(),
    );
    seen.into_inner().remove(0)
}

#[test]
fn an_added_bridge_takes_no_model_that_hangs_into_the_ground() {
    // on flat ground the river is shallow: the deck 2 m over the water has no room under it for the arch, which is
    // OpenStreetMap's choice for this road
    let (osm, added) = chosen("tertiary", 30.0, true, sloped());
    let BridgeKind::Model { model, .. } = &osm else {
        panic!("{osm}");
    };
    assert!(model.contains("stone"), "{model}");
    assert!(
        added.kind.to_string() != osm.to_string(),
        "{:?}",
        added.fallback
    );
    assert!(
        added.fallback.iter().any(
            |f| matches!(f, Fallback::ModelTooDeep { model: m, missing_m } if m == model && *missing_m > 1.0)
        ),
        "{:?}",
        added.fallback
    );
    // over ground 2 m lower a flat model has the room, and stays
    let (osm, added) = chosen_beside("residential", 0.0, true, sloped(), &|_| -2.0);
    assert_eq!(added.kind, osm, "{:?}", added.fallback);
    // a bridge of OpenStreetMap keeps its model, whatever room it has
    let (osm, mapped) = chosen("tertiary", 30.0, false, sloped());
    assert_eq!(mapped.kind, osm, "{:?}", mapped.fallback);
}

#[test]
fn a_road_that_turns_out_of_the_bed_needs_no_deck_beyond_it() {
    // crossings at a flat angle with a bend on each side: the cut ends where the road leaves the water, short of the
    // length a straight line at this angle would need
    for (run, rise) in [(12.0, 4.0), (15.0, 4.0), (20.0, 5.0)] {
        let flat = road(
            2,
            &[],
            &[
                (20, (200.0 - run, 120.0)),
                (22, (200.0 - run, 200.0 - rise)),
                (23, (200.0 + run, 200.0 + rise)),
                (21, (200.0 + run, 280.0)),
            ],
        );
        let map = Map::new(vec![eastward(WaterClass::River), flat]);
        let found = cuts(&map);
        assert_eq!(found.planned.len(), 1, "{run} {rise}: {:?}", found.refused);
        let crossing = &found.planned[0];
        let line = &map.graph.stretches[0];
        let decks: Vec<Deck> = found
            .spans
            .iter()
            .flat_map(|span| {
                let points = part(&line.points, span.from_m, span.to_m);
                points
                    .windows(2)
                    .map(|w| Deck {
                        stretch: line.id.clone(),
                        a: w[0],
                        b: w[1],
                        width: 6.0,
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let covered = |decks: &[Deck]| {
            crossing_covered(crossing, &line.points, &map.net, 2.0, decks, &[], &[])
        };
        assert!(covered(&decks), "{run} {rise}: {:?}", found.spans);
        // no deck is still no crossing
        assert!(!covered(&[]), "{run} {rise}");
    }
}

/// The part of a line from `from` to `to` metres.
fn part(points: &[Pt], from: f64, to: f64) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    let mut run = 0.0;
    for w in points.windows(2) {
        let length = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        let (a, b) = ((from - run).max(0.0), (to - run).min(length));
        if length > 0.0 && b >= a {
            for t in [a / length, b / length] {
                out.push((
                    w[0].0 + (w[1].0 - w[0].0) * t,
                    w[0].1 + (w[1].1 - w[0].1) * t,
                ));
            }
        }
        run += length;
    }
    out
}

#[test]
fn a_road_goes_on_where_it_meets_one_other_road_only() {
    let south = road(2, &[], &[(20, (200.0, 120.0)), (22, (200.0, 190.0))]);
    let north = road(
        3,
        &[("highway", "tertiary")],
        &[(22, (200.0, 190.0)), (21, (200.0, 280.0))],
    );
    let map = Map::new(vec![eastward(WaterClass::River), south, north]);
    let ids: Vec<&str> = map.graph.stretches.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(continued(&map.graph, ids[0]), vec![ids[1].to_string()]);
    assert_eq!(continued(&map.graph, ids[1]), vec![ids[0].to_string()]);
    assert_eq!(continued(&map.graph, "none").len(), 0);
}

#[test]
fn a_bridge_that_leaves_nothing_open_is_told_even_beside_an_open_one_of_the_same_road() {
    // one road over two rivers; the bridge over the southern one is made a fill
    let second = water(
        5,
        WaterClass::River,
        &[(51, (20.0, 300.0)), (52, (380.0, 300.0))],
    );
    let way = road(2, &[], &[(20, (200.0, 100.0)), (21, (200.0, 390.0))]);
    let map = Map::new(vec![eastward(WaterClass::River), second, way]);
    let rivers = cuts(&map);
    assert_eq!(rivers.planned.len(), 2, "{:?}", rivers.refused);
    let cut = cut_roads(&map.graph, &rivers, &[], &[]).cut;
    let catalog = water_catalog();
    let (graph, fits) = fit_spanning_bridges(
        &cut.graph,
        &|site| {
            if site
                .line
                .iter()
                .any(|p| (p.1 - 200.0).abs() < 1.0 || p.1 < 200.0)
            {
                let mut plain = choose(&catalog, site);
                plain.kind = BridgeKind::Fill;
                plain
            } else {
                choose(&catalog, site)
            }
        },
        &|p| height(&map, p),
        &BridgeWater {
            lines: &[],
            in_water: &|_| false,
            upper: &[],
        },
        &[],
        &map.rails,
        &cut.over_water,
        &cut.dry,
    );
    assert_eq!(fits.len(), 2, "{fits:?}");
    let told = roads_without_opening(&rivers, &graph, &fits);
    assert_eq!(told.len(), 1, "{told:?} {fits:?}");
    assert!((told[0].crossing.at.1 - 200.0).abs() < 1.0, "{told:?}");
    assert!(told[0].why.contains("nothing open"), "{}", told[0].why);
}

#[test]
fn a_cut_leaves_no_crumb_of_a_bridge_in_the_next_stretch() {
    let whole = Map::new(vec![eastward(WaterClass::River), northward(2, 200.0)]);
    let span = cuts(&whole).spans[0].clone();
    // two ways of one road that meet half a metre short of where the cut ends
    let end = 120.0 + span.to_m - 0.5;
    let south = road(2, &[], &[(20, (200.0, 120.0)), (22, (200.0, end))]);
    let north = road(
        3,
        &[("highway", "tertiary")],
        &[(22, (200.0, end)), (21, (200.0, 280.0))],
    );
    let map = Map::new(vec![eastward(WaterClass::River), south, north]);
    let found = cuts(&map);
    assert_eq!(found.spans.len(), 1, "{:?}", found.spans);
    assert!(
        found.spans[0].to_m >= end - 120.0 - 1e-6,
        "{:?}",
        found.spans
    );
}

#[test]
fn a_model_that_would_end_high_over_the_ground_beyond_its_cut_is_left_out() {
    // the ground falls 8 m away just beyond the river: a model longer than the cut would end in the air
    let falls = |p: Pt| {
        if (p.1 - 200.0).abs() > 11.0 {
            -8.0
        } else {
            -1.0
        }
    };
    let (_, added) = chosen_beside("residential", 0.0, true, sloped(), &falls);
    assert!(
        added
            .fallback
            .iter()
            .any(|f| matches!(f, Fallback::ModelEndsHigh { .. })),
        "{:?}",
        added.fallback
    );
}

#[test]
fn the_reason_of_a_fill_joined_of_two_ways_is_told() {
    // the ways meet before the middle of the river, so the crossing is read on the second while the joined bridge
    // has the id of the first
    for node in [196.0, 198.5] {
        let south = road(2, &[], &[(20, (200.0, 100.0)), (22, (200.0, node))]);
        let north = road(
            3,
            &[("highway", "unclassified")],
            &[(22, (200.0, node)), (21, (200.0, 390.0))],
        );
        let map = Map::new(vec![eastward(WaterClass::River), south, north]);
        let rivers = cuts(&map);
        let cut = cut_roads(&map.graph, &rivers, &[], &[]).cut;
        let catalog = water_catalog();
        let (graph, fits) = fit_spanning_bridges(
            &cut.graph,
            &|site| {
                let mut plain = choose(&catalog, site);
                plain.kind = BridgeKind::Fill;
                plain
            },
            &|p| height(&map, p),
            &BridgeWater {
                lines: &[],
                in_water: &|_| false,
                upper: &[],
            },
            &[],
            &map.rails,
            &cut.over_water,
            &cut.dry,
        );
        let told = roads_without_opening(&rivers, &graph, &fits);
        assert_eq!(told.len(), 1, "{node}: {told:?} {fits:?}");
    }
}

#[test]
fn a_bridge_counts_only_where_a_deck_stands_over_the_crossing() {
    // A bridge of OpenStreetMap that the build laid no deck for is no bridge in the figures, and no causeway either: its
    // water stays. A bridge Náves was to add and did not is a causeway (review finding M2 of water plan Task 8).
    use naves_core::water::crossings::CrossingCounts;
    let crossing = |line: &str, added: bool| WaterCrossing {
        line: line.to_string(),
        rail: true,
        reach: "1#0".to_string(),
        at: (0.0, 0.0),
        along_m: 0.0,
        angle_deg: 90.0,
        kind: CrossingKind::Bridge { added },
    };
    let crossings = [
        crossing("decked", false),
        crossing("bare", false),
        crossing("decked", true),
        crossing("bare", true),
    ];
    let counts = CrossingCounts::of(&crossings, true, &|c| c.line == "decked");
    assert_eq!(
        (
            counts.bridge,
            counts.no_bridge,
            counts.added_bridge,
            counts.causeway
        ),
        (1, 1, 1, 1),
        "{counts:?}"
    );
}

#[test]
fn a_ford_tells_how_far_the_water_came_down_under_it() {
    let mut map = Map::new(vec![eastward(WaterClass::Stream), northward(2, 300.0)]);
    map.ford_ways = BTreeSet::from([2]);
    let crossed = Crossed {
        graph: &map.graph,
        rails: &map.rails,
        net: &map.net,
        features: &map.features,
        tracks: &|_: &Stretch| 1,
        cell_m: 2.0,
    };
    let fords = fords(&map.crossings(), &crossed);
    assert_eq!(fords.len(), 1);
    // another road lies more than a metre down in the stream 100 m above the ford: the water of a small stream stands 0.6 m
    // under the ground already
    let first = map.levels();
    let low = Stand {
        at: (200.0, 200.0),
        height_m: 98.5,
        half_m: 3.0,
        heading: None,
    };
    let caps = Caps::of(
        &map.net,
        &first,
        &LakePlanes::default(),
        &[low],
        2.0,
        (2.0, 1.0),
    );
    let (now, _) = water_levels_under(&map.net, &map.base, &caps);
    let fallen = fords[0].fallen_m(&first, &now);
    assert!((0.4..1.0).contains(&fallen), "{fallen}");
    assert!(fords[0].fallen_m(&first, &first).abs() < 1e-9);
}
