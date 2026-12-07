// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A bridge that stands less than `LEVEL_MAX_M` above a road it crosses is level road there: the two roads meet in
//! an ordinary junction and the bridge is built as plain road. Water under the bridge keeps it a bridge.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::bridgekind::BridgeKind;
use naves_core::catalog::Family;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::conform::Conformed;
use naves_core::features::{Feature, FeatureKind, Source, WaterKind, WaterLine};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::project::Project;
use naves_core::validate::{Rule, Violation, check_roads};
use naves_export::generate::{FittedGraph, RoadPlan, Stages, fitted_graph_from, plan_roads_with};

/// A road of `family` through `nodes`; `bridge` sets the flag the build reads.
fn way_of(id: i64, nodes: &[i64], points: &[(f64, f64)], family: Family, bridge: bool) -> Feature {
    Feature {
        id: format!("osm/way/{id}/0"),
        way_id: id,
        source: Source::Osm,
        kind: FeatureKind::Road {
            family,
            drivable: true,
            bridge,
            tunnel: false,
            roundabout: false,
            layer: 1_i8.saturating_mul(i8::from(bridge)),
            use_sidepath: false,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
        },
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

/// A ramp: a `highway=*_link` way of `family` through `nodes`.
fn link_way(id: i64, nodes: &[i64], points: &[(f64, f64)], family: Family) -> Feature {
    let mut feature = way_of(id, nodes, points, family, false);
    if let FeatureKind::Road { link, .. } = &mut feature.kind {
        *link = true;
    }
    feature
}

/// 2048 m of flat ground at 4 m cells.
fn flat() -> Heightmap {
    Heightmap {
        size: 513,
        cell_m: 4.0,
        h: vec![100.0; 513 * 513],
    }
}

/// The same with a cutting `depth` metres deep along the track north to south at x = 500: the ground under the
/// bridge's crossing is that far below the ground at the bridge's ends.
fn cutting(depth: f32) -> Heightmap {
    let mut base = flat();
    for (index, h) in base.h.iter_mut().enumerate() {
        let u32 = |i: usize| u32::try_from(i).unwrap_or(0);
        let (col, row) = (u32(index % 513), u32(index / 513));
        let (x, y) = (f64::from(col) * 4.0, f64::from(row) * 4.0);
        if (492.0..=508.0).contains(&x) && (280.0..=560.0).contains(&y) {
            *h = 100.0 - depth;
        }
    }
    base
}

/// The same with a cutting `depth` metres deep along the road west to east at y = 420, from x = 300 to 700: the
/// ground under the crossing is that far below the ground at a north to south bridge's ends.
fn cutting_along_the_road(depth: f32) -> Heightmap {
    let mut base = flat();
    for (index, h) in base.h.iter_mut().enumerate() {
        let u32 = |i: usize| u32::try_from(i).unwrap_or(0);
        let (col, row) = (u32(index % 513), u32(index / 513));
        let (x, y) = (f64::from(col) * 4.0, f64::from(row) * 4.0);
        if (300.0..=700.0).contains(&x) && (412.0..=428.0).contains(&y) {
            *h = 100.0 - depth;
        }
    }
    base
}

/// A road north to south at x = 500 of the surface `along`, crossed by a 25 m bridge of the surface `across` west to
/// east at y = 420, with 87.5 m of that road before it and 87.5 m after it.
fn crossing() -> Vec<Feature> {
    crossing_of(Family::Asf3, Family::Asf3)
}

/// [`crossing`] with a surface per road: `across` is the road the bridge is on, `along` the road below it.
fn crossing_of(across: Family, along: Family) -> Vec<Feature> {
    vec![
        way_of(1, &[1, 2], &[(500.0, 300.0), (500.0, 540.0)], along, false),
        way_of(2, &[3, 4], &[(400.0, 420.0), (487.5, 420.0)], across, false),
        way_of(3, &[4, 5], &[(487.5, 420.0), (512.5, 420.0)], across, true),
        way_of(4, &[5, 6], &[(512.5, 420.0), (600.0, 420.0)], across, false),
    ]
}

/// [`crossing`] with a ramp of the primary class: the track is cut at (500, 460) and a link runs from there up to
/// (540, 420) on the bridge's road, east of the crossing.
fn crossing_with_a_ramp() -> Vec<Feature> {
    vec![
        way_of(
            1,
            &[1, 7],
            &[(500.0, 300.0), (500.0, 460.0)],
            Family::Asf3,
            false,
        ),
        way_of(
            7,
            &[7, 2],
            &[(500.0, 460.0), (500.0, 540.0)],
            Family::Asf3,
            false,
        ),
        way_of(
            2,
            &[3, 4],
            &[(400.0, 420.0), (487.5, 420.0)],
            Family::Asf3,
            false,
        ),
        way_of(
            3,
            &[4, 5],
            &[(487.5, 420.0), (512.5, 420.0)],
            Family::Asf3,
            true,
        ),
        way_of(
            4,
            &[5, 9],
            &[(512.5, 420.0), (540.0, 420.0)],
            Family::Asf3,
            false,
        ),
        way_of(
            8,
            &[9, 6],
            &[(540.0, 420.0), (600.0, 420.0)],
            Family::Asf3,
            false,
        ),
        link_way(20, &[7, 9], &[(500.0, 460.0), (540.0, 420.0)], Family::Asf1),
    ]
}

/// A track north to south at x = 500 with a 50 m bridge from y = 395 to y = 445, crossed by a primary road west to
/// east at y = 420. The bridge is the stretch `2:2-3`.
fn over_a_cutting() -> Vec<Feature> {
    vec![
        way_of(
            1,
            &[1, 2],
            &[(500.0, 300.0), (500.0, 395.0)],
            Family::Grav,
            false,
        ),
        way_of(
            2,
            &[2, 3],
            &[(500.0, 395.0), (500.0, 445.0)],
            Family::Grav,
            true,
        ),
        way_of(
            3,
            &[3, 4],
            &[(500.0, 445.0), (500.0, 540.0)],
            Family::Grav,
            false,
        ),
        way_of(
            4,
            &[5, 6],
            &[(300.0, 420.0), (700.0, 420.0)],
            Family::Asf1,
            false,
        ),
    ]
}

/// The bridge's stretch before it is split (see [`crossing`]).
const BRIDGE: &str = "3:4-5";
/// The road below it (see [`crossing`]).
const LOWER: &str = "1:1-2";

fn plan(base: &Heightmap) -> RoadPlan {
    plan_of(&crossing(), base)
}

/// The plan of `features` on `base`.
fn plan_of(features: &[Feature], base: &Heightmap) -> RoadPlan {
    let catalog = synthetic_catalog();
    plan_roads_with(
        features,
        &catalog,
        base,
        &[],
        &[],
        &frame(),
        Stages::DEFAULT,
        &[],
        &|_| {},
    )
    .unwrap()
}

/// The map frame the fixture is built in.
fn frame() -> MapGeo {
    MapGeo::new(&Project::new("LowBridge", 47.55, 12.975, 2048.0)).unwrap()
}

/// The findings of a plan's roads, with no terrain shaped by anything but the roads.
fn findings(plan: &RoadPlan) -> Vec<Violation> {
    let unshaped = Conformed {
        heightmap: Heightmap {
            size: 2,
            cell_m: 1.0,
            h: vec![0.0; 4],
        },
        max_cut_m: 0.0,
        max_fill_m: 0.0,
        conflicts: Vec::new(),
        capped: Vec::new(),
        buried: Vec::new(),
        floating: Vec::new(),
    };
    check_roads(
        &plan.placed.net,
        &plan.placed.profiles,
        &plan.placed.junctions,
        &unshaped,
        &[],
        &[],
        &[],
        &[],
        &frame(),
        &plan.dips,
    )
}

/// The fitted graph of the same roads with `water` under the bridges.
fn fitted(base: &Heightmap, water: &[WaterLine]) -> FittedGraph {
    let catalog = synthetic_catalog();
    let features = crossing();
    fitted_graph_from(
        &features,
        &catalog,
        base,
        Stages::DEFAULT,
        &|_| false,
        &[],
        &[],
        water,
    )
}

/// A stream 2 m wide running north to south through the crossing at x = 500.
fn stream() -> WaterLine {
    WaterLine {
        points: vec![(500.0, 405.0), (500.0, 435.0)],
        kind: WaterKind::Stream,
        width_m: None,
    }
}

/// Whether `kind` is plain road.
fn plain(kind: &BridgeKind) -> bool {
    matches!(kind, BridgeKind::Fill | BridgeKind::Embankment)
}

#[test]
fn a_bridge_with_nothing_above_the_road_below_becomes_a_level_crossing() {
    // both roads lie on the same flat ground, so the bridge's line stands 0 m above the road below: the two meet in
    // a crossing and the bridge is plain road
    let plan = plan(&flat());
    let levelled = &plan.placed.net.levelled;
    assert_eq!(levelled.len(), 1, "{levelled:?}");
    let found = &levelled[0];
    assert_eq!(found.bridge, BRIDGE, "{found:?}");
    assert_eq!(found.road, LOWER, "{found:?}");
    assert!(
        (found.at.0 - 500.0).abs() < 1e-6 && (found.at.1 - 420.0).abs() < 1e-6,
        "{found:?}"
    );
    assert!(found.height_m.abs() < 1e-6, "{found:?}");
    // the two roads share one node there: the crossings' four arms are the two halves of each road
    let shared = plan
        .graph
        .crossings
        .iter()
        .find(|c| (c.point.0 - 500.0).abs() < 1e-6 && (c.point.1 - 420.0).abs() < 1e-6)
        .unwrap_or_else(|| panic!("no junction at the crossing: {:?}", plan.graph.crossings));
    assert_eq!(shared.stretches.len(), 4, "{shared:?}");
    // the bridge is plain road on both sides of the crossing: no model, no panels
    let parts: Vec<_> = plan
        .placed
        .net
        .bridge_fits
        .iter()
        .filter(|f| f.stretch.starts_with(BRIDGE))
        .collect();
    assert_eq!(parts.len(), 2, "{:?}", plan.placed.net.bridge_fits);
    for fit in parts {
        assert!(plain(&fit.kind), "{:?}", fit.kind);
        assert!(fit.below.is_empty(), "{fit:?}");
    }
    // and nothing is asked to clear the road below
    assert!(
        plan.placed.profiles.clearances.is_empty(),
        "{:?}",
        plan.placed.profiles.clearances
    );
}

#[test]
fn a_bridge_that_stands_more_than_the_limit_above_the_road_stays_a_bridge() {
    // the same layout with the track 12 m down in a cutting: the bridge's line stands 12 m above the road below it,
    // more than LEVEL_MAX_M, so the bridge stays and keeps its clearance over the road
    let plan = plan(&cutting(12.0));
    assert!(
        plan.placed.net.levelled.is_empty(),
        "{:?}",
        plan.placed.net.levelled
    );
    let fit = plan
        .placed
        .net
        .bridge_fits
        .iter()
        .find(|f| f.stretch.starts_with(BRIDGE))
        .unwrap_or_else(|| panic!("no fit for {BRIDGE}: {:?}", plan.placed.net.bridge_fits));
    assert!(!plain(&fit.kind), "{:?}", fit.kind);
    assert!(
        !plan.placed.profiles.clearances.is_empty(),
        "no clearance was solved"
    );
}

#[test]
fn water_under_the_bridge_keeps_it_a_bridge() {
    // the flat layout, but a stream runs under the bridge through the crossing: water keeps the bridge, whatever its
    // height, so nothing is levelled
    let graph = fitted(&flat(), &[stream()]);
    assert!(graph.levelled.is_empty(), "{:?}", graph.levelled);
    let fit = graph
        .bridges
        .iter()
        .find(|f| f.stretch == BRIDGE)
        .unwrap_or_else(|| panic!("no fit for {BRIDGE}: {:?}", graph.bridges));
    assert!(!plain(&fit.kind), "{:?}", fit.kind);
    // the two roads keep their own nodes: no junction was made at the crossing
    assert!(
        graph.graph.crossings.iter().all(|c| c.stretches.len() != 4),
        "{:?}",
        graph.graph.crossings
    );
}

/// The road of [`crossing`] without the road below the bridge: a bridge over a cutting with a stream at its bottom.
fn over_a_stream_only() -> Vec<Feature> {
    crossing().into_iter().skip(1).collect()
}

fn fitted_over_stream(base: &Heightmap, features: &[Feature], water: &[WaterLine]) -> FittedGraph {
    fitted_graph_from(
        features,
        &synthetic_catalog(),
        base,
        Stages::DEFAULT,
        &|_| false,
        &[],
        &[],
        water,
    )
}

#[test]
fn a_low_bridge_over_a_small_stream_becomes_a_culvert_and_a_high_one_stays() {
    let features = over_a_stream_only();
    // the stream lies 4 m below the bridge's ends: a fill with a culvert
    let low = fitted_over_stream(&cutting(4.0), &features, &[stream()]);
    let fit = low.bridges.iter().find(|f| f.stretch == BRIDGE).unwrap();
    let BridgeKind::Culvert { crossings, .. } = &fit.kind else {
        panic!("{:?}", fit.kind);
    };
    assert_eq!(crossings.len(), 1);
    assert!((crossings[0].at.0 - 500.0).abs() < 1e-6, "{crossings:?}");
    assert!((crossings[0].height - 4.0).abs() < 1e-6, "{crossings:?}");
    assert!(fit.on_embankment);
    // 7 m: a bridge, as before
    let high = fitted_over_stream(&cutting(7.0), &features, &[stream()]);
    let fit = high.bridges.iter().find(|f| f.stretch == BRIDGE).unwrap();
    assert!(
        !matches!(fit.kind, BridgeKind::Culvert { .. }),
        "{:?}",
        fit.kind
    );
    assert!(!plain(&fit.kind), "{:?}", fit.kind);
}

#[test]
fn a_levelled_bridge_is_no_junction_on_a_deck_to_move() {
    // The levelled bridge's pieces are plain road, and the junctions at their ends are what levelling makes on
    // purpose: there is no part whose end a junction could sit on, so moving one off the deck is neither possible
    // nor wanted, and it is not reported.
    let plan = plan(&flat());
    let found = findings(&plan);
    let ends: Vec<_> = found
        .iter()
        .filter(|v| v.rule == Rule::BridgeEndAtJunction)
        .collect();
    assert!(ends.is_empty(), "{ends:?}");
}

/// The solved heights of every road whose stretch id starts with `prefix`, with the place of each.
fn heights_of(plan: &RoadPlan, prefix: &str) -> Vec<((f64, f64), f64)> {
    let mut out = Vec::new();
    for strip in &plan.placed.profiles.strips {
        for (k, slot) in strip.slots.iter().enumerate() {
            let Some(road) = plan.placed.net.roads.get(*slot) else {
                continue;
            };
            if !road.slot.stretch.starts_with(prefix) {
                continue;
            }
            for joint in [k, k + 1] {
                if let Some(&(x, y, z)) = strip.joints.get(joint) {
                    out.push(((x, y), z));
                }
            }
        }
    }
    out
}

/// The solved height of the junction nearest to `at`.
fn junction_height(plan: &RoadPlan, at: (f64, f64)) -> f64 {
    let near = |j: &naves_core::junctions::Junction| (j.at.0 - at.0).hypot(j.at.1 - at.1);
    plan.placed
        .junctions
        .points
        .iter()
        .min_by(|a, b| near(a).total_cmp(&near(b)))
        .map_or_else(|| panic!("no junction near {at:?}"), |j| j.height)
}

/// The solved height of the joint of the road `prefix` nearest to `at`.
fn height_near(plan: &RoadPlan, prefix: &str, at: (f64, f64)) -> f64 {
    let near = |h: &((f64, f64), f64)| (h.0.0 - at.0).hypot(h.0.1 - at.1);
    heights_of(plan, prefix)
        .into_iter()
        .min_by(|a, b| near(a).total_cmp(&near(b)))
        .map_or_else(|| panic!("no joint of {prefix} near {at:?}"), |h| h.1)
}

#[test]
fn a_primary_road_keeps_its_line_over_a_track_in_a_cutting() {
    // the track runs 6 m down in a cutting and crosses under a bridge of a primary road: the bridge's road ranks at
    // or above the road below, so its pieces keep the line of the whole bridge and the track climbs to it
    let plan = plan_of(&crossing_of(Family::Asf1, Family::Asf3), &cutting(6.0));
    let levelled = &plan.placed.net.levelled;
    assert_eq!(levelled.len(), 1, "{levelled:?}");
    assert!(levelled[0].line.is_some(), "{:?}", levelled[0]);
    // the bridge's ends lie on the ground at 100 m either side of the cutting, so its line is level there
    for ((x, y), height) in heights_of(&plan, BRIDGE) {
        assert!(
            (height - 100.0).abs() < 0.5,
            "the bridge's road is {height} m at ({x}, {y}), not on its line"
        );
    }
    // the junction at the crossing takes that line, and the track climbs to it
    assert!(
        (junction_height(&plan, (500.0, 420.0)) - 100.0).abs() < 0.5,
        "{:?}",
        plan.placed.junctions.points
    );
    assert!((height_near(&plan, LOWER, (500.0, 420.0)) - 100.0).abs() < 0.5);
    // the track's far ends stay in the cutting
    assert!(height_near(&plan, LOWER, (500.0, 300.0)) < 99.0);
}

#[test]
fn a_track_bridge_comes_down_to_the_primary_road_beneath_it() {
    // the other way round: a bridge of a track over a primary road that runs 6 m down in a cutting. The road below
    // ranks higher, so the track comes down to it, as the ground at the crossing says, and the primary road keeps its
    // own height there
    let plan = plan_of(&over_a_cutting(), &cutting_along_the_road(6.0));
    let levelled = &plan.placed.net.levelled;
    assert_eq!(levelled.len(), 1, "{levelled:?}");
    assert!(levelled[0].line.is_none(), "{:?}", levelled[0]);
    let at = (500.0, 420.0);
    let track = height_near(&plan, "2:2-3", at);
    let primary = height_near(&plan, "4:5-6", at);
    // both meet at the primary road's level, more than 3 m below the line the bridge's ends stand on
    assert!(
        (track - primary).abs() < 0.5,
        "track {track} m, primary {primary} m"
    );
    assert!(track < 97.0, "the track did not come down: {track} m");
    assert!((junction_height(&plan, at) - primary).abs() < 0.5);
}

#[test]
fn the_ramp_of_a_levelled_crossing_is_dropped() {
    // the track and the bridge's road meet level at (500, 420), so the ramp that brought the track up to the road is
    // not needed: it is dropped and reported, at the middle of its line
    let plan = plan_of(&crossing_with_a_ramp(), &flat());
    let ramps = &plan.placed.net.ramps;
    assert_eq!(ramps.len(), 1, "{ramps:?}");
    let ramp = &ramps[0];
    assert_eq!(ramp.ramp, "20:7-9", "{ramp:?}");
    assert_eq!(ramp.bridge, BRIDGE, "{ramp:?}");
    // the track is cut at (500, 460) for the ramp, so its stretch there is `1:1-7`
    assert_eq!(ramp.road, "1:1-7", "{ramp:?}");
    assert!(
        (ramp.at.0 - 520.0).abs() < 1.0 && (ramp.at.1 - 440.0).abs() < 1.0,
        "{ramp:?}"
    );
    // it is gone from the graph, and the two roads are left
    assert!(
        plan.graph
            .stretches
            .iter()
            .all(|s| !s.id.starts_with("20:")),
        "{:?}",
        plan.graph
            .stretches
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(plan.graph.stretches.iter().filter(|s| s.link).count(), 0);
    // and the build says so
    let found: Vec<_> = findings(&plan)
        .into_iter()
        .filter(|v| v.rule == Rule::RampDropped)
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].message.contains("20:7-9"), "{}", found[0].message);
    assert!(found[0].message.contains("dropped"), "{}", found[0].message);
}
