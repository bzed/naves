// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A short tunnel that a bridge crosses is built as an underpass: placed like any road below the bridge, found
//! under the deck and given the bridge's clearance.

#![expect(
    clippy::panic,
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::catalog::Family;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::features::{Feature, FeatureKind, Source};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::project::Project;
use naves_export::generate::{Stages, plan_roads_with};

/// A road of `family` through `nodes`; `bridge` and `tunnel` set the flags the build reads.
fn way(id: i64, nodes: &[i64], points: &[(f64, f64)], bridge: bool, tunnel: bool) -> Feature {
    Feature {
        id: format!("osm/way/{id}/0"),
        way_id: id,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family: Family::Asf3,
            drivable: true,
            bridge,
            tunnel,
            roundabout: false,
            layer: 1_i8.saturating_mul(i8::from(bridge)),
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
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

/// 2048 m of flat ground at 4 m cells, with the track along x = 500 in a cutting 12 m deep: the bridge over it stands
/// 12 m above the road below (a bridge that stands less than 10 m above a road it crosses is level road there, see
/// `naves_core::bridgekind::LEVEL_MAX_M`).
fn flat() -> Heightmap {
    let mut base = Heightmap {
        size: 513,
        cell_m: 4.0,
        h: vec![100.0; 513 * 513],
    };
    for (index, h) in base.h.iter_mut().enumerate() {
        let u32 = |i: usize| u32::try_from(i).unwrap_or(0);
        let (col, row) = (u32(index % 513), u32(index / 513));
        let (x, y) = (f64::from(col) * 4.0, f64::from(row) * 4.0);
        if (492.0..=508.0).contains(&x) && (280.0..=560.0).contains(&y) {
            *h = 88.0;
        }
    }
    base
}

/// A track from the south, its `tunnel` part between `from` and `to` at y, under a 25 m bridge that runs west to
/// east at y = 420.
fn bridge_over_a_tunnel(tunnel: f64) -> Vec<Feature> {
    let (from, to) = (420.0 - tunnel / 2.0, 420.0 + tunnel / 2.0);
    vec![
        way(1, &[1, 2], &[(500.0, 300.0), (500.0, from)], false, false),
        way(2, &[2, 3], &[(500.0, from), (500.0, to)], false, true),
        way(3, &[3, 4], &[(500.0, to), (500.0, 540.0)], false, false),
        way(4, &[5, 6], &[(400.0, 420.0), (487.5, 420.0)], false, false),
        way(5, &[6, 7], &[(487.5, 420.0), (512.5, 420.0)], true, false),
        way(6, &[7, 8], &[(512.5, 420.0), (600.0, 420.0)], false, false),
    ]
}

fn plan(tunnel: f64) -> naves_export::generate::RoadPlan {
    let catalog = synthetic_catalog();
    let base = flat();
    let features = bridge_over_a_tunnel(tunnel);
    let frame = MapGeo::new(&Project::new("Underpass", 47.55, 12.975, 2048.0)).unwrap();
    plan_roads_with(
        &features,
        &catalog,
        &base,
        &[],
        &[],
        &frame,
        Stages::NO_PLANTS,
        &[],
        &|_| {},
    )
    .unwrap()
}

/// The plan of a bridge over a `tunnel` metres of track drawn as a tunnel, with what the build found below it.
fn below_of(tunnel: f64) -> (naves_export::generate::RoadPlan, String, String) {
    let plan = plan(tunnel);
    assert_eq!(
        plan.placed.net.underpasses.len(),
        1,
        "{:?}",
        plan.placed.net.underpasses
    );
    let (underpass, bridge) = {
        let found = plan
            .placed
            .net
            .underpasses
            .first()
            .unwrap_or_else(|| panic!("no underpass: {:?}", plan.placed.net.underpasses));
        (found.stretch.clone(), found.bridge.clone())
    };
    (plan, underpass, bridge)
}

#[test]
fn a_tunnel_under_a_bridge_is_placed_and_gets_the_clearance() {
    // 40 m of tunnel: long enough to own a piece of the road below
    let (plan, underpass, bridge) = below_of(40.0);
    let net = &plan.placed.net;
    let fit = net
        .bridge_fits
        .iter()
        .find(|f| f.stretch == bridge)
        .unwrap_or_else(|| panic!("no fit for {bridge}: {:?}", net.bridge_fits));
    let below = fit
        .below
        .iter()
        .find(|b| b.lower == underpass)
        .unwrap_or_else(|| panic!("{underpass} is not below {bridge}: {fit:?}"));
    assert!(below.placed, "{below:?}");
    assert!(
        !plan.placed.profiles.clearances.is_empty(),
        "no clearance was solved: {:?}",
        plan.placed.profiles.clearances
    );
}

#[test]
fn a_tunnel_shorter_than_a_piece_is_still_placed_and_cleared() {
    // 5 m of tunnel: shorter than a piece of its surface, so the pieces that cover it carry the id of the plain
    // ways on either side, and the underpass owns none of its own
    let (plan, underpass, bridge) = below_of(5.0);
    let net = &plan.placed.net;
    let fit = net
        .bridge_fits
        .iter()
        .find(|f| f.stretch == bridge)
        .unwrap_or_else(|| panic!("no fit for {bridge}: {:?}", net.bridge_fits));
    let below = fit
        .below
        .iter()
        .find(|b| b.lower == underpass)
        .unwrap_or_else(|| panic!("{underpass} is not below {bridge}: {fit:?}"));
    // the road below is there: the pieces under the deck are the ones of the road through the underpass
    assert!(below.placed, "{below:?}");
    // and the bridge keeps its clearance over it, as over any road below
    let clearance = plan
        .placed
        .profiles
        .clearances
        .iter()
        .find(|c| (c.at.0 - below.at.0).abs() < 1.0 && (c.at.1 - below.at.1).abs() < 1.0)
        .unwrap_or_else(|| {
            panic!(
                "no clearance at {:?}: {:?}",
                below.at, plan.placed.profiles.clearances
            )
        });
    assert!(
        clearance.reached >= 4.45,
        "{:?}",
        plan.placed.profiles.clearances
    );
    assert!(
        !plan.placed.profiles.clearances.is_empty(),
        "no clearance was solved: {:?}",
        plan.placed.profiles.clearances
    );
}
