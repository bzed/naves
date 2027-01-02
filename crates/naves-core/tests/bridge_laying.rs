// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Laying what an OpenStreetMap bridge is built from: panel grids, and models that are centred or lie the way
//! the stretch runs.

#![expect(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use naves_core::bridgekind::{
    BridgeFit, BridgeKind, BridgeSite, BridgeWater, choose, fit_bridges, fit_bridges_with_water,
    panel_grid,
};
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, PieceCatalog, Slab};
use naves_core::features::{Feature, FeatureKind, Source, WaterKind, WaterLine};
use naves_core::objects::road_objects;
use naves_core::roadnet::{RoadGraph, build_graph};
use naves_core::roadplace::{
    PlacedKind, PlacedNetwork, PlacedRoad, place_network, place_network_over,
};

fn feature(way: i64, family: Family, bridge: bool, nodes: &[i64], pts: &[(f64, f64)]) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family,
            drivable: true,
            bridge,
            tunnel: false,
            roundabout: false,
            layer: 0,
            use_sidepath: false,
            oneway: naves_core::features::Oneway::No,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
        },
        points: pts.to_vec(),
        nodes: nodes.to_vec(),
    }
}

/// A road along y = 500 with a bridge of `span` metres from x = 400.
fn bridged(family: Family, span: f64) -> Vec<Feature> {
    vec![
        feature(1, family, false, &[1, 2], &[(100.0, 500.0), (400.0, 500.0)]),
        feature(
            2,
            family,
            true,
            &[2, 3],
            &[(400.0, 500.0), (400.0 + span, 500.0)],
        ),
        feature(
            3,
            family,
            false,
            &[3, 4],
            &[(400.0 + span, 500.0), (900.0, 500.0)],
        ),
    ]
}

fn fitted(
    features: &[Feature],
    ground: &dyn Fn((f64, f64)) -> f64,
) -> (PlacedNetwork, Vec<BridgeFit>, PieceCatalog) {
    let catalog = synthetic_catalog();
    let (graph, fits) = fit_bridges(
        &build_graph(features),
        &|site| choose(&catalog, site),
        ground,
    );
    let net = place_network(&graph, &catalog).unwrap();
    (net, fits, catalog)
}

/// The same with a stream 2.6 m wide (too wide for a culvert) crossing under the bridge at x = 403: something is underneath it, so a model is
/// what the fixture gets (a bridge with nothing underneath is plain road, see [`choose`]).
fn fitted_over_a_stream(
    features: &[Feature],
    ground: &dyn Fn((f64, f64)) -> f64,
) -> (PlacedNetwork, Vec<BridgeFit>, PieceCatalog) {
    let catalog = synthetic_catalog();
    let (graph, fits) = fit_bridges_with_water(
        &build_graph(features),
        &|site| choose(&catalog, site),
        ground,
        &BridgeWater {
            lines: &[WaterLine {
                way: 0,
                points: vec![(403.0, 450.0), (403.0, 550.0)],
                kind: WaterKind::Stream,
                width_m: Some(2.6),
                intermittent: false,
            }],
            in_water: &|_| false,
            upper: &[],
        },
        &[],
    );
    let net = place_network(&graph, &catalog).unwrap();
    (net, fits, catalog)
}

fn flat(_: (f64, f64)) -> f64 {
    0.0
}

/// The graph of `features`, fitted and placed with every bridge laid as a panel grid `grid` at its own size as if
/// the table had given it: what the table gives over a crossing no model spans, without that crossing in the
/// fixture. Everything else the fitting does (the lead on the bridge's axis, the report) happens as usual.
fn panelled(
    features: &[Feature],
    grid: (usize, usize),
) -> (RoadGraph, PlacedNetwork, PieceCatalog) {
    let catalog = synthetic_catalog();
    let panels = |site: &BridgeSite| {
        let mut choice = choose(&catalog, site);
        choice.kind = BridgeKind::Panels {
            count: grid.0,
            abreast: grid.1,
            scale: 1.0,
        };
        choice.length = site.length;
        choice.grown = (0.0, 0.0);
        choice.slid = 0.0;
        choice.below.clear();
        choice.on_embankment = false;
        choice
    };
    let (graph, _) = fit_bridges(&build_graph(features), &panels, &flat);
    let net = place_network(&graph, &catalog).unwrap();
    (graph, net, catalog)
}

fn slab(catalog: &PieceCatalog) -> Slab {
    catalog
        .panels()
        .iter()
        .min_by(|a, b| a.model.cmp(&b.model))
        .unwrap()
        .clone()
}

fn bridges(net: &PlacedNetwork) -> Vec<&PlacedRoad> {
    net.roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Bridge)
        .collect()
}

fn wrap(a: f64) -> f64 {
    (a + PI).rem_euclid(TAU) - PI
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn a_nine_metre_bridge_on_gravel_is_three_panels_three_metres_apart() {
    let slab_side = slab(&synthetic_catalog());
    let (n, k, s) = panel_grid(9.0, 6.0, &slab_side);
    assert_eq!((n, k), (3, 1));
    assert!(close(s, 1.0, 1e-9));
    let (_, net, catalog) = panelled(&bridged(Family::Grav, 9.0), (n, k));
    let slab = slab(&catalog);
    let panels: Vec<_> = road_objects(&net)
        .into_iter()
        .filter(|o| o.model == slab.model)
        .collect();
    assert_eq!(panels.len(), 3, "{panels:?}");
    let mut xs: Vec<f64> = panels.iter().map(|o| o.x).collect();
    xs.sort_by(f64::total_cmp);
    for (i, x) in xs.iter().enumerate() {
        assert!(close(*x, 401.5 + 3.0 * i as f64, 1e-6), "{xs:?}");
    }
    for o in &panels {
        // the line runs east (heading 90 degrees); the panel's long side lies across the road
        assert!(close(wrap(o.yaw - PI), 0.0, 1e-6), "{}", o.yaw);
        assert!(close(o.y, 500.0, 1e-6) && close(o.scale, 1.0, 1e-9));
    }
    // no road piece lies under the panels
    for r in &net.roads {
        if r.kind == PlacedKind::Piece {
            let x = f64::midpoint(r.start.x, r.end.x);
            assert!(!(400.5..408.5).contains(&x), "{r:?}");
        }
    }
    // the stretch is a real bridge: its roads are bridge roads covering exactly the grid
    let b = bridges(&net);
    assert_eq!(b.len(), 3);
    assert!(close(b[0].start.x, 400.0, 1e-6) && close(b[2].end.x, 409.0, 1e-6));
    for pair in b.windows(2) {
        assert!(close(pair[0].end.x, pair[1].start.x, 1e-6));
    }
}

#[test]
fn a_panel_grid_reaches_into_both_banks() {
    // a 10 m bridge: four 3 m panels, the grid centred on it, so that it starts a metre before the bridge and
    // ends a metre after it
    let (n, k, s) = panel_grid(10.0, 6.0, &slab(&synthetic_catalog()));
    assert_eq!((n, k), (4, 1));
    assert!(close(s, 1.0, 1e-9));
    let (_, net, catalog) = panelled(&bridged(Family::Grav, 10.0), (n, k));
    let slab = slab(&catalog);
    let panels: Vec<_> = road_objects(&net)
        .into_iter()
        .filter(|o| o.model == slab.model)
        .collect();
    assert_eq!(panels.len(), 4, "{panels:?}");
    let mut xs: Vec<f64> = panels.iter().map(|o| o.x).collect();
    xs.sort_by(f64::total_cmp);
    for (i, x) in xs.iter().enumerate() {
        // one panel per step, the first one starting a metre before the bridge's start at 400
        let step = 3.0 * (i as f64 + 0.5);
        assert!(close(*x, 399.0 + step, 1e-6), "{xs:?}");
    }
    // every panel at its own size, its long side across the line running east
    for o in &panels {
        assert!(close(o.scale, 1.0, 1e-12), "{o:?}");
        assert!(close(wrap(o.yaw - PI), 0.0, 1e-6), "{o:?}");
    }
    // the grid's own ends: a metre into each bank, every panel at its own size
    let b = bridges(&net);
    assert_eq!(b.len(), 4);
    assert!(close(b[0].start.x, 399.0, 1e-6), "{b:?}");
    assert!(close(b[3].end.x, 411.0, 1e-6), "{b:?}");
    for r in &b {
        assert!(close(r.scale, 1.0, 1e-12), "{r:?}");
    }
}

#[test]
fn a_grid_two_abreast_lies_either_side_of_the_line() {
    let (n, k, s) = panel_grid(8.85, 12.0, &slab(&synthetic_catalog()));
    assert_eq!((n, k), (3, 2));
    let (_, net, catalog) = panelled(&bridged(Family::Asf1, 8.85), (n, k));
    let slab = slab(&catalog);
    let panels: Vec<_> = road_objects(&net)
        .into_iter()
        .filter(|o| o.model == slab.model)
        .collect();
    assert_eq!(panels.len(), n * k);
    // the grid is a whole number of steps long and centred on the bridge, so it starts `over` before it
    let step = slab.along * s;
    let over = (f64::from(u32::try_from(n).unwrap()) * step - 8.85) / 2.0;
    let start = 400.0 - over;
    let mut xs: Vec<f64> = panels.iter().map(|o| o.x).collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| close(*a, *b, 1e-6));
    assert_eq!(xs.len(), n);
    for (i, x) in xs.iter().enumerate() {
        let expect = start + step * (i as f64 + 0.5);
        assert!(close(*x, expect, 1e-6), "{xs:?}");
    }
    let half = slab.across * s / 2.0;
    for o in &panels {
        assert!(close(o.scale, s, 1e-9));
        assert!(
            close((o.y - 500.0).abs(), half, 1e-6),
            "{} is not {half} from the line",
            o.y
        );
    }
    // every road of the grid is one step wide as a grid
    for r in bridges(&net) {
        assert_eq!(r.abreast, 2);
        assert!(close(r.width, 2.0 * slab.across * s, 1e-6));
    }
}

#[test]
fn a_panel_grid_follows_a_bend_on_the_headings_of_the_line() {
    // a bridge of two segments: 6 m east, then 6 m north-east, so that 4 panels of 3 m start a step on each
    let features = vec![
        feature(
            1,
            Family::Grav,
            false,
            &[1, 2],
            &[(100.0, 500.0), (400.0, 500.0)],
        ),
        feature(
            2,
            Family::Grav,
            true,
            &[2, 5, 3],
            &[
                (400.0, 500.0),
                (406.0, 500.0),
                (410.242_640_687_119_3, 504.242_640_687_119_3),
            ],
        ),
        feature(
            3,
            Family::Grav,
            false,
            &[3, 4],
            &[
                (410.242_640_687_119_3, 504.242_640_687_119_3),
                (700.0, 504.242_640_687_119_3),
            ],
        ),
    ];
    let (n, _, s) = panel_grid(10.0, 6.0, &slab(&synthetic_catalog()));
    assert!(close(s, 1.0, 1e-9));
    let (_, net, catalog) = panelled(&features, (n, 1));
    let slab = slab(&catalog);
    let panels: Vec<_> = road_objects(&net)
        .into_iter()
        .filter(|o| o.model == slab.model)
        .collect();
    assert!(panels.len() >= 3, "{panels:?}");
    let yaws: Vec<f64> = panels.iter().map(|o| o.yaw).collect();
    assert!(
        yaws.iter().any(|y| close(wrap(y - PI), 0.0, 1e-3)),
        "{yaws:?}"
    );
    assert!(
        yaws.iter()
            .any(|y| close(wrap(y - (FRAC_PI_2 + PI / 4.0)), 0.0, 1e-3)),
        "{yaws:?}"
    );
}

#[test]
fn no_object_of_a_bridge_is_scaled_unless_it_is_a_panel() {
    for (family, span) in [
        (Family::Grav, 9.0),
        (Family::Asf1, 8.85),
        (Family::Asf1, 60.0),
        (Family::Grav, 22.0),
        (Family::Asf3, 14.1),
    ] {
        let (net, _, catalog) = fitted(&bridged(family, span), &flat);
        let panel = slab(&catalog).model;
        for r in bridges(&net) {
            assert!(
                r.model == panel || close(r.scale, 1.0, 1e-12),
                "{family:?} {span}: {r:?}"
            );
        }
        for o in road_objects(&net) {
            assert!(
                o.model == panel || close(o.scale, 1.0, 1e-12),
                "{family:?} {span}: {o:?}"
            );
        }
    }
}

#[test]
fn a_model_shorter_than_its_bridge_lies_over_the_crossing() {
    // a 25 m bridge over a valley with a road crossing under its middle: no model spans 25 m and the posts of
    // bridge_wood_25 do not reach the valley, so the 19.7 m bridge_wood2 lies over the crossing, centred on it,
    // with the road around it on an embankment
    let valley = |p: (f64, f64)| {
        if (405.0..420.0).contains(&p.0) {
            -6.0
        } else {
            0.0
        }
    };
    for reversed in [false, true] {
        let mut features = bridged(Family::Grav, 25.0);
        // a 5 m road crossing under the bridge 12.5 m along it
        features.push(feature(
            9,
            Family::Mud,
            false,
            &[20, 21],
            &[(412.5, 470.0), (412.5, 530.0)],
        ));
        if reversed {
            // stored from the east end, walked from the west
            features[0].nodes = vec![8, 9];
            features[1].nodes = vec![9, 1];
            features[2].nodes = vec![1, 7];
        }
        let (net, fits, _) = fitted(&features, &valley);
        match &fits[0].kind {
            BridgeKind::Model { model, count } => {
                assert!(model.ends_with("bridge_wood2.p3d"), "{model}");
                assert_eq!(*count, 1);
            }
            other => panic!("{other:?}"),
        }
        // centred on the crossing at 12.5 m, so it starts 2.65 m into the bridge and stops as far short of its end
        assert!(close(fits[0].part_start, 2.65, 1e-6), "{:?}", fits[0]);
        assert!(
            close(fits[0].grown.0, -2.65, 1e-6) && close(fits[0].grown.1, -2.65, 1e-6),
            "{:?}",
            fits[0]
        );
        let b = bridges(&net);
        assert_eq!(b.len(), 1);
        let (lo, hi) = (b[0].start.x.min(b[0].end.x), b[0].start.x.max(b[0].end.x));
        assert!(
            close(lo, 402.65, 1e-6) && close(hi, 422.35, 1e-6),
            "{lo} {hi}"
        );
        assert!(close(b[0].scale, 1.0, 1e-12));
        // no gap where the model reaches past the bridge's own end into nothing
        assert!(net.gaps.is_empty(), "{:?}", net.gaps);
    }
}

#[test]
fn bridge_ways_that_follow_each_other_are_one_bridge_and_abut() {
    // two bridge ways that follow each other are one bridge (a fork is in the next test)
    let features = vec![
        feature(
            1,
            Family::Asf1,
            false,
            &[1, 2],
            &[(100.0, 500.0), (400.0, 500.0)],
        ),
        feature(
            2,
            Family::Asf1,
            true,
            &[2, 3],
            &[(400.0, 500.0), (417.0, 500.0)],
        ),
        feature(
            3,
            Family::Asf1,
            true,
            &[3, 4],
            &[(417.0, 500.0), (434.0, 500.0)],
        ),
        feature(
            4,
            Family::Asf1,
            false,
            &[4, 5],
            &[(434.0, 500.0), (800.0, 500.0)],
        ),
    ];
    let (net, fits, _) = fitted_over_a_stream(&features, &flat);
    assert_eq!(fits.len(), 1, "joined: {fits:?}");
    let b = bridges(&net);
    assert_ne!(b.len(), 0);
    for pair in b.windows(2) {
        assert!(close(pair[0].end.x, pair[1].start.x, 0.01), "{pair:?}");
    }
}

#[test]
fn a_model_lies_from_the_start_of_its_stretch_whichever_way_it_is_walked() {
    use naves_core::roadplace::bridge_for;
    // the bridge's stored start is the lower node: at the east end where the node ids run the other way
    for nodes in [[2, 3], [3, 2], [9, 1]] {
        let catalog = synthetic_catalog();
        let mut features = bridged(Family::Grav, 22.0);
        if nodes == [9, 1] {
            // the road is walked from the west, the bridge is stored from the east
            features[0].nodes = vec![8, 9];
            features[1].nodes = vec![9, 1];
            features[2].nodes = vec![1, 7];
        }
        if nodes == [3, 2] {
            // the same road drawn the other way round
            for f in &mut features {
                f.points.reverse();
                f.nodes.reverse();
            }
        }
        let (graph, fits) = fit_bridges_with_water(
            &build_graph(&features),
            &|site| choose(&catalog, site),
            &flat,
            &BridgeWater {
                lines: &[WaterLine {
                    way: 0,
                    points: vec![(403.0, 450.0), (403.0, 550.0)],
                    kind: WaterKind::Stream,
                    width_m: Some(2.6),
                    intermittent: false,
                }],
                in_water: &|_| false,
                upper: &[],
            },
            &[],
        );
        let net = place_network(&graph, &catalog).unwrap();
        let stretch = graph
            .stretches
            .iter()
            .find(|s| s.id == fits[0].stretch)
            .unwrap();
        let first = *stretch.points.first().unwrap();
        let last = *stretch.points.last().unwrap();
        let laid = bridges(&net);
        assert_eq!(laid.len(), 1);
        let model = bridge_for(&catalog, Family::Grav)
            .into_iter()
            .find(|m| m.model == laid[0].model)
            .unwrap();
        // the world position of the model's first port
        let (sin, cos) = laid[0].origin.heading.sin_cos();
        let (east, north) = (model.start.x, model.start.z);
        let at = (
            laid[0].origin.x + east * cos + north * sin,
            laid[0].origin.y - east * sin + north * cos,
        );
        let away = |p: (f64, f64)| (at.0 - p.0).hypot(at.1 - p.1);
        assert!(
            away(first) < away(last),
            "{nodes:?}: {at:?} {first:?} {last:?}"
        );
    }
}

#[test]
fn a_panel_grid_is_one_level_deck_that_covers_exactly_the_grid() {
    use naves_core::heightmap::Heightmap;
    use naves_core::junctions::find_junctions;
    use naves_core::profile::solve_clearing;
    use naves_core::sideslope::side_slopes;

    let features = bridged(Family::Grav, 9.0);
    let (n, _, _) = panel_grid(9.0, 6.0, &slab(&synthetic_catalog()));
    let (graph, net, catalog) = panelled(&features, (n, 1));
    // a gentle slope up to the east, 2 m per 100 m
    let (size, cell) = (101_u32, 10.0_f32);
    let mut h = Vec::new();
    for _row in 0..size {
        for col in 0..size {
            h.push(f64::from(col) as f32 * cell * 0.02);
        }
    }
    let hm = Heightmap {
        size,
        cell_m: cell,
        h,
    };
    let junctions = find_junctions(&net, &graph, &hm);
    let thickness = |c: &naves_core::roadnet::BridgeOverRoad| {
        naves_core::bridgekind::crossing_thickness(&catalog, c)
    };
    let (profiles, _) = solve_clearing(
        &net,
        &hm,
        &junctions,
        &side_slopes(&net, &hm),
        &graph,
        &thickness,
    )
    .unwrap();
    let mut deck = Vec::new();
    for strip in &profiles.strips {
        for (i, flag) in strip.bridge.iter().enumerate() {
            if *flag {
                deck.push((strip.joints[i], strip.joints[i + 1]));
            }
        }
    }
    assert_eq!(deck.len(), 3, "{deck:?}");
    assert!(close(deck[0].0.0, 400.0, 1e-6) && close(deck[2].1.0, 409.0, 1e-6));
    // one level deck
    let level = deck[0].0.2;
    assert!(
        deck.iter()
            .all(|d| close(d.0.2, level, 1e-6) && close(d.1.2, level, 1e-6))
    );
}

/// The pieces of the chain right before and right after the bridge roads of `net`.
fn neighbours(net: &PlacedNetwork) -> (&PlacedRoad, &PlacedRoad, &PlacedRoad, &PlacedRoad) {
    let first = net
        .roads
        .iter()
        .position(|r| r.kind == PlacedKind::Bridge)
        .unwrap();
    let last = net
        .roads
        .iter()
        .rposition(|r| r.kind == PlacedKind::Bridge)
        .unwrap();
    (
        net.roads.get(first - 1).unwrap(),
        net.roads.get(first).unwrap(),
        net.roads.get(last).unwrap(),
        net.roads.get(last + 1).unwrap(),
    )
}

/// A road east along y = 500, a 12 m gravel bridge leaving it at `deg` degrees, and the road going on at that
/// heading, with a narrow road crossing under the middle of the bridge (a bridge that bends right over a road is a
/// panel grid): the bridge's end points, in map metres.
fn turned_bridge(deg: f64) -> (Vec<Feature>, [(f64, f64); 2]) {
    let (dx, dy) = (deg.to_radians().cos(), deg.to_radians().sin());
    let bridge_end = (400.0 + 12.0 * dx, 500.0 + 12.0 * dy);
    let (nx, ny) = (-dy, dx);
    let middle = (400.0 + 6.0 * dx, 500.0 + 6.0 * dy);
    let features = vec![
        feature(
            1,
            Family::Grav,
            false,
            &[1, 2],
            &[(100.0, 500.0), (400.0, 500.0)],
        ),
        feature(
            2,
            Family::Grav,
            true,
            &[2, 3],
            &[(400.0, 500.0), bridge_end],
        ),
        feature(
            3,
            Family::Grav,
            false,
            &[3, 4],
            &[bridge_end, (400.0 + 300.0 * dx, 500.0 + 300.0 * dy)],
        ),
        feature(
            9,
            Family::Mud,
            false,
            &[20, 21],
            &[
                (middle.0 - 40.0 * nx, middle.1 - 40.0 * ny),
                (middle.0 + 40.0 * nx, middle.1 + 40.0 * ny),
            ],
        ),
    ];
    (features, [(400.0, 500.0), bridge_end])
}

fn gap_between(a: &naves_core::roadfit::Pose, b: &naves_core::roadfit::Pose) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn kink_between(a: &naves_core::roadfit::Pose, b: &naves_core::roadfit::Pose) -> f64 {
    wrap(a.heading - b.heading).abs().to_degrees()
}

#[test]
fn a_grid_joins_the_road_before_and_after_it_whatever_the_turn_at_its_ends() {
    use naves_core::roadfit::{GAP_CLOSED_M, KINK_TOLERATED_DEG};
    for deg in [10.0, 30.0, 66.0] {
        let (features, _) = turned_bridge(deg);
        let (n, _, _) = panel_grid(12.0, 6.0, &slab(&synthetic_catalog()));
        let (_, net, catalog) = panelled(&features, (n, 1));
        let panel = slab(&catalog).model;
        let (before, first, last, after) = neighbours(&net);
        assert_eq!(first.model, panel);
        for (a, b, what) in [
            (before.end, first.start, "before"),
            (last.end, after.start, "after"),
        ] {
            assert!(
                gap_between(&a, &b) <= GAP_CLOSED_M,
                "{deg} degrees, {what}: gap {}",
                gap_between(&a, &b)
            );
            assert!(
                kink_between(&a, &b) <= KINK_TOLERATED_DEG + 1e-3,
                "{deg} degrees, {what}: kink {}",
                kink_between(&a, &b)
            );
        }
        assert!(net.gaps.is_empty(), "{deg} degrees: {:?}", net.gaps);
    }
}

/// An 8 m road, then a bridge leaving it at 30 degrees, then the road going on at that heading: the road before
/// the bridge has no room for a lead.
fn bridge_after_a_stub() -> (Vec<Feature>, (f64, f64)) {
    let (dx, dy) = (30.0_f64.to_radians().cos(), 30.0_f64.to_radians().sin());
    let end = (400.0 + 9.0 * dx, 500.0 + 9.0 * dy);
    let features = vec![
        feature(
            1,
            Family::Grav,
            false,
            &[1, 2],
            &[(392.0, 500.0), (400.0, 500.0)],
        ),
        feature(2, Family::Grav, true, &[2, 3], &[(400.0, 500.0), end]),
        feature(
            3,
            Family::Grav,
            false,
            &[3, 4],
            &[end, (400.0 + 300.0 * dx, 500.0 + 300.0 * dy)],
        ),
    ];
    (features, end)
}

#[test]
fn a_neighbour_with_no_room_for_a_lead_is_left_as_it_was_and_still_reaches_the_grid() {
    use naves_core::roadfit::GAP_CLOSED_M;
    let (features, _) = bridge_after_a_stub();
    let catalog = synthetic_catalog();
    let built = build_graph(&features);
    let (n, _, _) = panel_grid(9.0, 6.0, &slab(&catalog));
    let (graph, net, _) = panelled(&features, (n, 1));
    let find = |g: &naves_core::roadnet::RoadGraph| {
        g.stretches
            .iter()
            .find(|s| s.id.starts_with("1:"))
            .unwrap()
            .points
            .clone()
    };
    assert_eq!(find(&graph), find(&built), "nothing is moved");
    // it arrives where the grid starts, on its own heading
    let (before, first, _, _) = neighbours(&net);
    assert!(
        gap_between(&before.end, &first.start) <= GAP_CLOSED_M,
        "{before:?}"
    );
    // the turn that is left is a kink finding at the bridge, not a gap
    assert!(net.gaps.is_empty(), "{:?}", net.gaps);
    assert!(
        net.kinks
            .iter()
            .any(|k| (k.at.0 - 400.0).hypot(k.at.1 - 500.0) < 1.0 && k.heading_error_deg > 5.0),
        "{:?}",
        net.kinks
    );
}

#[test]
fn a_heading_miss_alone_at_a_bridge_is_a_kink_and_no_gap() {
    // two grids of three panels meet at a fork of three bridges at 150 degrees: the pose after the first is not on
    // the second
    let arm = |deg: f64| {
        (
            400.0 + 9.0 * deg.to_radians().cos(),
            500.0 + 9.0 * deg.to_radians().sin(),
        )
    };
    let features = vec![
        feature(1, Family::Grav, true, &[1, 2], &[(400.0, 500.0), arm(0.0)]),
        feature(
            2,
            Family::Grav,
            true,
            &[1, 3],
            &[(400.0, 500.0), arm(150.0)],
        ),
        feature(
            3,
            Family::Grav,
            true,
            &[1, 4],
            &[(400.0, 500.0), arm(270.0)],
        ),
    ];
    let (_, net, _) = panelled(&features, (3, 1));
    assert!(
        net.kinks.iter().any(|k| k.heading_error_deg > 5.0),
        "a heading-only miss is a finding: {:?}",
        net.kinks
    );
    // a heading miss is not a position gap: `improves` and `road_gap` count positions only
    assert!(net.gaps.iter().all(|g| g.gap_m > 0.5), "{:?}", net.gaps);
}

#[test]
fn a_junction_port_away_from_a_bridge_reports_no_kink() {
    // the same road network without a bridge: a fit to a junction port that ends turned is not a finding
    let features = vec![
        feature(
            1,
            Family::Asf3,
            false,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(
            2,
            Family::Asf3,
            false,
            &[2, 4],
            &[(500.0, 500.0), (560.0, 900.0)],
        ),
        feature(
            3,
            Family::Asf3,
            false,
            &[3, 5],
            &[(900.0, 500.0), (905.0, 900.0)],
        ),
    ];
    let net = place_network(&build_graph(&features), &synthetic_catalog()).unwrap();
    assert!(net.kinks.is_empty(), "{:?}", net.kinks);
}

#[test]
fn the_steps_of_a_bent_grid_run_from_chord_end_to_chord_end() {
    // a bridge of two segments: 9 m east, then 9 m north-east
    let features = vec![
        feature(
            1,
            Family::Grav,
            false,
            &[1, 2],
            &[(100.0, 500.0), (400.0, 500.0)],
        ),
        feature(
            2,
            Family::Grav,
            true,
            &[2, 5, 3],
            &[(400.0, 500.0), (409.0, 500.0), (415.36, 506.36)],
        ),
        feature(
            3,
            Family::Grav,
            false,
            &[3, 4],
            &[(415.36, 506.36), (700.0, 506.36 + 284.64)],
        ),
    ];
    let (n, _, _) = panel_grid(18.0, 6.0, &slab(&synthetic_catalog()));
    let (_, net, _) = panelled(&features, (n, 1));
    let steps: Vec<&PlacedRoad> = bridges(&net);
    assert!(steps.len() >= 4, "{}", steps.len());
    for step in &steps {
        let chord = (step.end.x - step.start.x).atan2(step.end.y - step.start.y);
        assert!(
            close(wrap(chord - step.start.heading), 0.0, 1e-9),
            "{step:?}"
        );
        assert!(close(wrap(chord - step.end.heading), 0.0, 1e-9), "{step:?}");
        let mid = (
            f64::midpoint(step.start.x, step.end.x),
            f64::midpoint(step.start.y, step.end.y),
        );
        assert!(close(step.origin.x, mid.0, 1e-9) && close(step.origin.y, mid.1, 1e-9));
    }
}

#[test]
fn the_lead_changes_the_neighbour_only_within_what_it_replaces() {
    use naves_core::bridgekind::Lead;
    let (features, _) = turned_bridge(30.0);
    let catalog = synthetic_catalog();
    let built = build_graph(&features);
    let (graph, fits) = fit_bridges(&built, &|site| choose(&catalog, site), &flat);
    let Lead::Laid {
        straight,
        replaced,
        turn_deg,
    } = fits[0].lead.0
    else {
        panic!("{:?}", fits[0].lead);
    };
    // the deck grows into the 30 degree turn of the road, so that road leaves the deck's end heading by less than the
    // 30 degrees it leaves the bridge's own line by, and the lead is as long as the pieces need
    assert!(turn_deg > 20.0 && turn_deg < 30.0, "{turn_deg}");
    assert!(
        straight >= 4.0 && replaced >= straight + 4.0,
        "{straight} {replaced}"
    );
    let before = |g: &naves_core::roadnet::RoadGraph| {
        g.stretches
            .iter()
            .find(|s| s.id.starts_with("1:"))
            .unwrap()
            .points
            .clone()
    };
    let (old, new) = (before(&built), before(&graph));
    // the deck grows into the road before it, so that road ends where the deck begins; the lead leaves that place on
    // the deck's axis, and the road beyond `replaced` metres from it is the road it was
    let node = *new.last().unwrap();
    assert!(
        close(node.0, 400.0 - fits[0].grown.0, 1e-3),
        "{node:?} for {:?}",
        fits[0].grown
    );
    let axis = new[new.len() - 2];
    // the deck lies on the chord between the ends of the stretch it spans, and the lead leaves the node on that
    // chord's heading for `straight` metres, towards the road it takes over
    let deck = graph
        .stretches
        .iter()
        .find(|s| s.id.starts_with("2:"))
        .unwrap();
    let far = *deck
        .points
        .iter()
        .max_by(|a, b| {
            (a.0 - node.0)
                .hypot(a.1 - node.1)
                .total_cmp(&(b.0 - node.0).hypot(b.1 - node.1))
        })
        .unwrap();
    let (ux, uy) = (node.0 - far.0, node.1 - far.1);
    let run = ux.hypot(uy);
    assert!(
        close(axis.0, node.0 + straight * ux / run, 1e-6)
            && close(axis.1, node.1 + straight * uy / run, 1e-6),
        "{axis:?} of {node:?} on {far:?}"
    );
    assert_eq!(old.first(), new.first());
    assert!(
        new.len() == 3
            || new
                .iter()
                .rev()
                .skip(2)
                .all(|p| old.contains(p) || p.0 <= node.0 - replaced + 1e-6)
    );
}

/// A line of `arc` metres on a circle of `radius`, in steps of 1 m, from the origin, heading east and turning left
/// (north).
fn arc_line(radius: f64, arc: f64) -> Vec<(f64, f64)> {
    let point = |s: f64| {
        let a = s / radius;
        (radius * a.sin(), radius * (1.0 - a.cos()))
    };
    let mut line = vec![point(0.0)];
    let mut s = 0.0;
    while s + 1.0 < arc {
        s += 1.0;
        line.push(point(s));
    }
    line.push(point(arc));
    line
}

/// The way `id` from `points`, one node per point from `first` on (as in a real way); its last node.
fn way(id: i64, family: Family, bridge: bool, points: &[(f64, f64)], first: i64) -> (Feature, i64) {
    let nodes: Vec<i64> = (0..points.len())
        .map(|i| first + i64::try_from(i).unwrap())
        .collect();
    let last = *nodes.last().unwrap();
    (feature(id, family, bridge, &nodes, points), last)
}

/// A road along y = 500 with a bridge that follows a circle of `radius` over `arc` metres from x = 400, the road
/// after it going on in the direction the bridge ends in.
fn curved_bridge(family: Family, radius: f64, arc: f64) -> Vec<Feature> {
    let line: Vec<(f64, f64)> = arc_line(radius, arc)
        .into_iter()
        .map(|(x, y)| (400.0 + x, 500.0 + y))
        .collect();
    let Some(end) = line.last().copied() else {
        return Vec::new();
    };
    let before = line.iter().rev().nth(1).copied().unwrap_or(end);
    let len = (end.0 - before.0).hypot(end.1 - before.1);
    let mut after = vec![end];
    for i in 1..=30 {
        let d = 10.0 * f64::from(i);
        after.push((
            end.0 + d * (end.0 - before.0) / len,
            end.1 + d * (end.1 - before.1) / len,
        ));
    }
    let (one, at) = way(1, family, false, &[(100.0, 500.0), (400.0, 500.0)], 1);
    let (two, at) = way(2, family, true, &line, at);
    let (three, _) = way(3, family, false, &after, at);
    vec![one, two, three]
}

/// The graph of `features`, fitted and placed with every bridge laid as a curve chain of `count` copies of `model`,
/// as if the table had given it: what the table gives over a crossing no single model follows, without that
/// crossing in the fixture.
fn chained(features: &[Feature], (model, count): (&str, usize)) -> (PlacedNetwork, PieceCatalog) {
    let catalog = synthetic_catalog();
    let force = |site: &BridgeSite| {
        let mut choice = choose(&catalog, site);
        choice.kind = BridgeKind::Curve {
            model: model.to_string(),
            count,
        };
        choice.length = site.length;
        choice.grown = (0.0, 0.0);
        choice.slid = 0.0;
        choice.below.clear();
        choice.on_embankment = true;
        choice
    };
    let (graph, _) = fit_bridges(&build_graph(features), &force, &flat);
    let net = place_network(&graph, &catalog).unwrap();
    (net, catalog)
}

#[test]
fn a_curve_chain_is_laid_chord_by_chord() {
    // a 45 m bridge on a 200 m radius in two chords of the concrete bridge (21.1 m): every deck is a chord of the
    // line, its ends lie on the line, and the next deck starts at the port the one before it ends at
    let catalog = synthetic_catalog();
    let model = naves_core::roadplace::bridge_for(&catalog, Family::Asf3)
        .first()
        .unwrap()
        .model
        .clone();
    let radius = 200.0;
    let (net, _) = chained(&curved_bridge(Family::Asf3, radius, 45.0), (&model, 2));
    let mut decks: Vec<PlacedRoad> = bridges(&net)
        .into_iter()
        .filter(|r| r.model == model)
        .cloned()
        .collect();
    assert_eq!(decks.len(), 2, "{decks:?}");
    decks.sort_by(|a, b| a.start.x.total_cmp(&b.start.x));
    let centre = (400.0, 500.0 + radius);
    for r in &decks {
        assert!(close(r.scale, 1.0, 1e-12), "{r:?}");
        for port in [r.start, r.end] {
            let d = (port.x - centre.0).hypot(port.y - centre.1);
            assert!(close(d, radius, 1e-3), "{port:?} is {d} m from the centre");
        }
    }
    // the second deck starts where the first one ends
    assert!(
        close(decks[1].start.x, decks[0].end.x, 1e-3)
            && close(decks[1].start.y, decks[0].end.y, 1e-3),
        "{decks:?}"
    );
    // and it is turned against the first by what 21.1 m of a 200 m radius turn: 6.05 degrees
    let turn = wrap(decks[1].origin.heading - decks[0].origin.heading)
        .abs()
        .to_degrees();
    assert!(close(turn, 6.05, 0.05), "{turn}");
}

/// A panel row 24 m long `approach` metres from a T junction, the road going on for `beyond` metres to another one.
fn between_junctions(approach: f64, beyond: f64) -> (RoadGraph, String) {
    bent_between_junctions(approach, beyond, 0.0)
}

/// [`between_junctions`] where the roads turn at the row: each leaves it `bend` metres sideways per metre.
fn bent_between_junctions(approach: f64, beyond: f64, bend: f64) -> (RoadGraph, String) {
    let road = |way, nodes: &[i64], points: &[(f64, f64)]| {
        feature(way, Family::Asf1, false, nodes, points)
    };
    let (start, end) = (500.0 + approach, 500.0 + approach + 24.0);
    let (near, far) = (400.0 - bend * approach, 400.0 + bend * beyond);
    let mut features = vec![
        road(
            1,
            &[10, 1, 11],
            &[(near - 300.0, 500.0), (near, 500.0), (near + 300.0, 500.0)],
        ),
        road(2, &[1, 2], &[(near, 500.0), (400.0, start)]),
        feature(
            3,
            Family::Asf1,
            true,
            &[2, 3],
            &[(400.0, start), (400.0, end)],
        ),
        road(4, &[3, 4], &[(400.0, end), (far, end + beyond)]),
    ];
    features.push(road(
        5,
        &[12, 4, 13],
        &[
            (far - 300.0, end + beyond),
            (far, end + beyond),
            (far + 300.0, end + beyond),
        ],
    ));
    let catalog = synthetic_catalog();
    let panels = |site: &BridgeSite| {
        let mut choice = choose(&catalog, site);
        choice.kind = BridgeKind::Panels {
            count: 8,
            abreast: 2,
            scale: 1.0,
        };
        choice.length = site.length;
        choice.grown = (0.0, 0.0);
        choice.slid = 0.0;
        choice.below.clear();
        choice.on_embankment = false;
        choice
    };
    let (graph, _) = fit_bridges(&build_graph(&features), &panels, &flat);
    let row = graph
        .stretches
        .iter()
        .find(|s| s.bridge)
        .unwrap()
        .id
        .clone();
    (graph, row)
}

#[test]
fn no_gap_stays_beside_a_row_that_was_added_and_an_openstreetmap_one_stays() {
    let catalog = synthetic_catalog();
    let mut without = 0;
    // from a few metres behind the junction, as on the map at (2910, 5964) and (3084, 5938), to roads that
    // the pieces fill all but a rest of, as at (6846, 7680)
    for approach in (6..60).map(|i| f64::from(i) * 0.7) {
        for beyond in [30.0, 7.0, 4.0] {
            let (graph, row) = between_junctions(approach, beyond);
            let osm = place_network(&graph, &catalog).unwrap();
            without += osm.gaps.len();
            let added = BTreeSet::from([row]);
            let net = place_network_over(&graph, &catalog, &added).unwrap();
            assert!(
                net.gaps.is_empty(),
                "{approach:.1} {beyond}: {:?}",
                net.gaps
            );
        }
    }
    assert!(without > 0, "nothing to close");
}

#[test]
fn a_row_moved_to_where_the_pieces_stop_tells_what_they_miss_beside_it() {
    let catalog = synthetic_catalog();
    let net = |approach: f64| {
        let (graph, row) = bent_between_junctions(approach, 9.0, 0.15);
        place_network_over(&graph, &catalog, &BTreeSet::from([row])).unwrap()
    };
    // the road bends at the row: the pieces end 1.5 m beside the line, where the row cannot follow them
    let beside = net(16.6);
    assert!(
        beside.gaps.iter().any(|g| (g.gap_m - 1.51).abs() < 0.1),
        "{:?}",
        beside.gaps
    );
    // here they stop short along the line, and the row goes back to them: nothing is left to tell
    let short = net(19.4);
    assert!(short.gaps.is_empty(), "{:?}", short.gaps);
}

#[test]
fn a_row_goes_on_to_a_junction_that_less_road_than_a_piece_would_be_left_to() {
    let catalog = synthetic_catalog();
    // the road goes through the row and on to a junction where a side road joins it
    for beyond in (21..=32).map(|i| f64::from(i) * 0.3 + 1.0) {
        let road = |way, bridge, nodes: &[i64], a: f64, b: f64| {
            feature(way, Family::Asf1, bridge, nodes, &[(400.0, a), (400.0, b)])
        };
        let node = 524.0 + beyond;
        let graph = build_graph(&[
            road(1, false, &[1, 2], 300.0, 500.0),
            road(2, true, &[2, 3], 500.0, 524.0),
            road(3, false, &[3, 4], 524.0, node),
            road(5, false, &[4, 6], node, node + 176.0),
            feature(
                9,
                Family::Asf3,
                false,
                &[4, 7],
                &[(400.0, node), (520.0, node)],
            ),
        ]);
        let panels = |site: &BridgeSite| {
            let mut choice = choose(&catalog, site);
            choice.kind = BridgeKind::Panels {
                count: 8,
                abreast: 2,
                scale: 1.0,
            };
            choice.length = site.length;
            choice.grown = (0.0, 0.0);
            choice.slid = 0.0;
            choice.below.clear();
            choice.on_embankment = false;
            choice
        };
        let (graph, _) = fit_bridges(&graph, &panels, &flat);
        let row = graph
            .stretches
            .iter()
            .find(|s| s.bridge)
            .unwrap()
            .id
            .clone();
        let net = place_network_over(&graph, &catalog, &BTreeSet::from([row])).unwrap();
        assert!(net.gaps.is_empty(), "{beyond:.1}: {:?}", net.gaps);
    }
}

/// The farthest a piece of the road turns from east in its last 20 m before x = 400.
fn turn_before_the_deck(net: &PlacedNetwork) -> f64 {
    let turns: Vec<f64> = net
        .roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Piece && r.start.x < 399.0 && r.end.x > 380.0)
        .filter(|r| r.end.x < 401.0)
        .map(|r| wrap((r.end.x - r.start.x).atan2(r.end.y - r.start.y) - FRAC_PI_2).abs())
        .collect();
    assert!(!turns.is_empty(), "no road piece before the deck");
    turns.into_iter().fold(0.0, f64::max).to_degrees()
}

#[test]
fn a_road_turns_towards_a_deck_early_and_not_in_its_last_metres() {
    // the road bends by 40 degrees 22 m before the bridge
    let knee = (378.0, 500.0);
    let (dx, dy) = (40.0_f64.to_radians().cos(), 40.0_f64.to_radians().sin());
    let start = (knee.0 - 150.0 * dx, knee.1 - 150.0 * dy);
    let mut features = bridged(Family::Grav, 9.0);
    features[0] = feature(
        1,
        Family::Grav,
        false,
        &[1, 5, 2],
        &[start, knee, (400.0, 500.0)],
    );
    // a model, laid over a stream
    let (model, _, _) = fitted_over_a_stream(&features, &flat);
    assert!(
        turn_before_the_deck(&model) < 20.0,
        "model: {}",
        turn_before_the_deck(&model)
    );
    // a panel grid
    let (n, _, _) = panel_grid(9.0, 6.0, &slab(&synthetic_catalog()));
    let (_, panels, _) = panelled(&features, (n, 1));
    assert!(
        turn_before_the_deck(&panels) < 20.0,
        "panels: {}",
        turn_before_the_deck(&panels)
    );
}
