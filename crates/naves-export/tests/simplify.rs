// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The build with a simplification step switched on: a slip triangle at a T becomes one T junction piece.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::catalog::Family;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::features::{Feature, FeatureKind, Oneway, Source};
use naves_core::heightmap::Heightmap;
use naves_core::netclean::Switches;
use naves_core::roadplace::PlacedKind;
use naves_export::generate::{Stages, fitted_graph_switched, place_once_with};

fn road_of(family: Family, way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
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
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
        },
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

/// A through road with a side road that ends in a slip triangle at the through road (area 60 m2).
fn triangle_t() -> Vec<Feature> {
    vec![
        road_of(
            Family::Asf1,
            1,
            &[1, 2, 3, 4],
            &[(0.0, -50.0), (0.0, -5.0), (0.0, 5.0), (0.0, 50.0)],
        ),
        road_of(Family::Asf2, 2, &[5, 6], &[(-60.0, 0.0), (-12.0, 0.0)]),
        road_of(Family::Asf2, 3, &[6, 2], &[(-12.0, 0.0), (0.0, -5.0)]),
        road_of(Family::Asf2, 4, &[6, 3], &[(-12.0, 0.0), (0.0, 5.0)]),
    ]
}

fn flat() -> Heightmap {
    Heightmap {
        size: 129,
        cell_m: 4.0,
        h: vec![100.0; 129 * 129],
    }
}

/// The report of the clean-up and the T pieces placed near the triangle, with the island step `on` or off.
fn run(on: bool) -> (usize, Vec<(f64, f64)>) {
    let catalog = synthetic_catalog();
    let base = flat();
    // the roads lie around the origin: shift them into the heightmap
    let shift = 256.0;
    let features: Vec<Feature> = triangle_t()
        .into_iter()
        .map(|mut f| {
            for p in &mut f.points {
                *p = (p.0 + shift, p.1 + shift);
            }
            f
        })
        .collect();
    let fitted = fitted_graph_switched(
        &features,
        &naves_core::buildings::network::RoadChanges::default(),
        &catalog,
        &base,
        Stages::NO_PLANTS,
        &|_| false,
        &[],
        &[],
        &[],
        Switches {
            islands: on,
            bypasses: false,
            carriageways: false,
            stagger: false,
            square: false,
        },
        None,
        None,
    );
    let placed = place_once_with(
        &fitted.graph,
        &catalog,
        &base,
        &[],
        &[],
        &[],
        &fitted.levelled,
    )
    .unwrap();
    let junctions = placed
        .net
        .roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Junction)
        .map(|r| (r.origin.x - shift, r.origin.y - shift))
        .collect();
    (fitted.clean.islands.len(), junctions)
}

#[test]
fn the_island_step_puts_one_t_junction_where_the_triangle_was() {
    let (collapsed, junctions) = run(true);
    assert_eq!(collapsed, 1);
    assert!(
        junctions.iter().any(|&(x, y)| x.hypot(y) < 6.0),
        "no junction piece at the origin: {junctions:?}"
    );
    let (collapsed, _) = run(false);
    assert_eq!(collapsed, 0);
}

/// The clean-up report of a side road at 30 degrees to a through road, the square-join step `on` or off.
type Points = Vec<(f64, f64)>;

fn squared(on: bool) -> (usize, usize, Points, Points) {
    let catalog = synthetic_catalog();
    let base = flat();
    let (x, y) = (256.0, 256.0);
    let (c, s) = (30.0_f64.to_radians().cos(), 30.0_f64.to_radians().sin());
    let features = vec![
        road_of(
            Family::Asf1,
            1,
            &[1, 2, 3],
            &[(x - 100.0, y), (x, y), (x + 100.0, y)],
        ),
        road_of(
            Family::City,
            2,
            &[2, 4],
            &[(x, y), (x + 100.0 * c, y + 100.0 * s)],
        ),
    ];
    let fitted = fitted_graph_switched(
        &features,
        &naves_core::buildings::network::RoadChanges::default(),
        &catalog,
        &base,
        Stages::NO_PLANTS,
        &|_| false,
        &[],
        &[],
        &[],
        Switches {
            islands: false,
            bypasses: false,
            carriageways: false,
            stagger: false,
            square: on,
        },
        None,
        None,
    );
    let side = fitted
        .built
        .stretches
        .iter()
        .find(|s| s.family == Family::City)
        .unwrap();
    let placed = place_once_with(
        &fitted.graph,
        &catalog,
        &base,
        &[],
        &[],
        &[],
        &fitted.levelled,
    )
    .unwrap();
    let junctions = placed
        .net
        .roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Junction)
        .map(|r| (r.origin.x, r.origin.y))
        .collect();
    (
        fitted.clean.squared.len(),
        fitted.clean.not_squared.len(),
        side.points.clone(),
        junctions,
    )
}

#[test]
fn the_square_join_step_bends_the_side_road_when_it_is_switched_on() {
    let (done, kept, points, junctions) = squared(true);
    assert_eq!((done, kept), (1, 0));
    // the end of the side road is on the through road, where the arc ends
    let end = points.first().unwrap();
    assert!((end.1 - 256.0).abs() < 1e-6, "{end:?}");
    let (done, kept, straight, flat_junctions) = squared(false);
    assert_eq!((done, kept), (0, 0));
    assert!((straight.first().unwrap().0 - 256.0).abs() < 1e-6);
    // and the node slid along the through road, away from where the two lines cross
    assert!((end.0 - 256.0).abs() > 1.0, "{end:?}");
    // the placement puts a T piece at the squared node, and none at the flat join
    assert!(
        !flat_junctions
            .iter()
            .any(|&(x, y)| (x - 256.0).hypot(y - 256.0) < 6.0),
        "{flat_junctions:?}"
    );
    assert!(
        junctions
            .iter()
            .any(|&(x, y)| (x - end.0).hypot(y - end.1) < 6.0),
        "no junction piece at {end:?}: {junctions:?}"
    );
}
