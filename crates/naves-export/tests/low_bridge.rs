// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A bridge that stands less than `LEVEL_MAX_M` above a road it crosses is level road there: the two roads meet in
//! an ordinary junction and the bridge is built as plain road. Water under the bridge keeps it a bridge.

#![expect(
    clippy::unwrap_used,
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
fn way(id: i64, nodes: &[i64], points: &[(f64, f64)], bridge: bool) -> Feature {
    Feature {
        id: format!("osm/way/{id}/0"),
        way_id: id,
        source: Source::Osm,
        kind: FeatureKind::Road {
            family: Family::Asf3,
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
        },
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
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

/// A track north to south at x = 500, crossed by a 25 m bridge of the same surface west to east at y = 420, with
/// 87.5 m of that road before it and 87.5 m after it. The bridge is the stretch `3:4-5`.
fn crossing() -> Vec<Feature> {
    vec![
        way(1, &[1, 2], &[(500.0, 300.0), (500.0, 540.0)], false),
        way(2, &[3, 4], &[(400.0, 420.0), (487.5, 420.0)], false),
        way(3, &[4, 5], &[(487.5, 420.0), (512.5, 420.0)], true),
        way(4, &[5, 6], &[(512.5, 420.0), (600.0, 420.0)], false),
    ]
}

/// The bridge's stretch before it is split (see [`crossing`]).
const BRIDGE: &str = "3:4-5";
/// The road below it (see [`crossing`]).
const LOWER: &str = "1:1-2";

fn plan(base: &Heightmap) -> RoadPlan {
    let catalog = synthetic_catalog();
    let features = crossing();
    plan_roads_with(
        &features,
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
