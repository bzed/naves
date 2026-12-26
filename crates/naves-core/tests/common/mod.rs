// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Synthetic road features shared by the clean-up tests.

#![allow(dead_code, reason = "each test file uses some of the helpers")]

use naves_core::catalog::Family;
use naves_core::features::{Feature, FeatureKind, Oneway, Source};

/// A road of way `way` with every attribute given.
pub fn road_with(
    way: i64,
    family: Family,
    oneway: Oneway,
    bridge: bool,
    held: bool,
    nodes: &[i64],
    points: &[(f64, f64)],
) -> Feature {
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
            oneway,
            paving: None,
            held,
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

/// A one-way road of way `way` on `layer`.
pub fn road_on_layer(
    way: i64,
    family: Family,
    oneway: Oneway,
    layer: i8,
    nodes: &[i64],
    points: &[(f64, f64)],
) -> Feature {
    let mut f = road_with(way, family, oneway, false, false, nodes, points);
    if let FeatureKind::Road { layer: l, .. } = &mut f.kind {
        *l = layer;
    }
    f
}

/// One stretch of a roundabout (one-way, in the direction drawn).
pub fn ring_road(family: Family, way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let mut f = road_with(way, family, Oneway::Forward, false, false, nodes, points);
    if let FeatureKind::Road { roundabout, .. } = &mut f.kind {
        *roundabout = true;
    }
    f
}

/// A two-way road of the family.
pub fn road_of(family: Family, way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    road_with(way, family, Oneway::No, false, false, nodes, points)
}

/// A plain two-way `Asf3` road.
pub fn road(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    road_of(Family::Asf3, way, nodes, points)
}

/// A through road with a side road that ends in a slip triangle at the through road (area 60 m2).
pub fn triangle_t() -> Vec<Feature> {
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

/// One road drawn as two one-way ways around a 3 m wide island.
pub fn lens() -> Vec<Feature> {
    let f = Family::Asf2;
    vec![
        road_of(f, 1, &[0, 1], &[(-50.0, 0.0), (0.0, 0.0)]),
        road_with(
            2,
            f,
            Oneway::Forward,
            false,
            false,
            &[1, 10, 2],
            &[(0.0, 0.0), (50.0, 1.5), (100.0, 0.0)],
        ),
        road_with(
            3,
            f,
            Oneway::Forward,
            false,
            false,
            &[2, 11, 1],
            &[(100.0, 0.0), (50.0, -1.5), (0.0, 0.0)],
        ),
        road_of(f, 4, &[2, 3], &[(100.0, 0.0), (150.0, 0.0)]),
    ]
}

/// The four roads of a square block of 30 m, `(0,0) (30,0) (30,30) (0,30)`, nodes 1 to 4, of the family. Every second
/// side is held, so that the four sides stay four stretches (equal neighbours would be one loop).
pub fn square_of(family: Family) -> Vec<Feature> {
    let corners = [(0.0, 0.0), (30.0, 0.0), (30.0, 30.0), (0.0, 30.0)];
    let mut features = Vec::new();
    for (i, (&from, &to)) in corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .enumerate()
    {
        let a = i64::try_from(i + 1).unwrap_or(0);
        let b = a % 4 + 1;
        features.push(road_with(
            a,
            family,
            Oneway::No,
            false,
            i % 2 == 1,
            &[a, b],
            &[from, to],
        ));
    }
    features
}

/// The block of 30 m of `Asf3`.
pub fn square() -> Vec<Feature> {
    square_of(Family::Asf3)
}

/// A road of way `way` that is a bridge or a tunnel on `layer`.
pub fn deck_road(
    way: i64,
    family: Family,
    oneway: Oneway,
    tunnel: bool,
    layer: i8,
    nodes: &[i64],
    points: &[(f64, f64)],
) -> Feature {
    let mut f = road_with(way, family, oneway, !tunnel, false, nodes, points);
    if let FeatureKind::Road {
        layer: l,
        tunnel: t,
        ..
    } = &mut f.kind
    {
        *l = layer;
        *t = tunnel;
    }
    f
}

/// A way along x from (-50, 0) [1] over (0, 0) [2] and (30, 0) [3] to (80, 0) [4], of `City`.
pub fn bypass_way1() -> Feature {
    road_of(
        Family::City,
        1,
        &[1, 2, 3, 4],
        &[(-50.0, 0.0), (0.0, 0.0), (30.0, 0.0), (80.0, 0.0)],
    )
}

/// A loop that leaves its road at [2], runs 70 m round over (0, 20) [5] and (30, 20) [6] and comes back at [3],
/// 30 m further on (reach 20 m).
pub fn bypass_loop() -> Vec<Feature> {
    vec![
        bypass_way1(),
        road_of(
            Family::City,
            2,
            &[2, 5, 6, 3],
            &[(0.0, 0.0), (0.0, 20.0), (30.0, 20.0), (30.0, 0.0)],
        ),
    ]
}

/// A loop of three ways that passes under its road in a tunnel (way 3): [2] to (15, -8) [5], the tunnel to
/// (15, 8) [6], then over (25, 15) [7] back to [3].
pub fn bypass_under_road() -> Vec<Feature> {
    vec![
        bypass_way1(),
        road_of(Family::Asf3, 2, &[2, 5], &[(0.0, 0.0), (15.0, -8.0)]),
        deck_road(
            3,
            Family::Asf3,
            Oneway::No,
            true,
            -1,
            &[5, 6],
            &[(15.0, -8.0), (15.0, 8.0)],
        ),
        road_of(
            Family::Asf3,
            4,
            &[6, 7, 3],
            &[(15.0, 8.0), (25.0, 15.0), (30.0, 0.0)],
        ),
    ]
}
