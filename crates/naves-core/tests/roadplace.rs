// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Placing the road network: pieces, junctions, side roads, end caps, tunnels.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_precision_loss,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeSet;

use naves_core::bridgekind::{BridgeWater, choose, fit_bridges_with_water};
use naves_core::catalog::testing::{
    synthetic_catalog, synthetic_models, synthetic_models_with_bridges, width,
};
use naves_core::catalog::{Family, PieceCatalog};
use naves_core::dips::{Dip, DipAction, decide};
use naves_core::features::{Feature, FeatureKind, Source, WaterKind, WaterLine};
use naves_core::netclean::{CutAccess, entries_without_road};
use naves_core::overlay_end::{
    CAP_OVER_TOLERATED_M, CAP_VISIBLE_INSIDE_M, EndUnder, SHOWS_TOLERATED_M, cap_visible_m,
    default_depth, exposure,
};
use naves_core::roadfit::{GAP_CLOSED_M, KINK_TOLERATED_DEG, Pose};
use naves_core::roadnet::{T_ARM_MAX_DEG, build_graph, collapse_small_rings, with_bridge_spans};
use naves_core::roadplace::{
    BRIDGE_PIVOT_MAX_DEG, PlacedKind, PlacedNetwork, PlacedRoad, bridge_for, longest_bridge,
    place_network,
};

fn feature(way: i64, family: Family, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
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

fn place(features: &[Feature]) -> PlacedNetwork {
    place_network(&build_graph(features), &synthetic_catalog()).unwrap()
}

fn place_in(features: &[Feature], catalog: &PieceCatalog) -> PlacedNetwork {
    place_network(&build_graph(features), catalog).unwrap()
}

/// The synthetic models without the end caps of `families`: such a family still ends at a square cut under another
/// road, which is what the tests of the depth search look at (the maps end a road with its family's cap instead).
fn catalog_without_caps(families: &[Family]) -> PieceCatalog {
    let mut models = synthetic_models();
    models.retain(|path, _| {
        !families
            .iter()
            .any(|f| path.contains(&format!("{}_6konec", f.prefix())))
    });
    PieceCatalog::from_models(&models).expect("the models are complete")
}

fn catalog() -> PieceCatalog {
    synthetic_catalog()
}

/// A junction side port in the world: position and heading.
fn world_port(road: &PlacedRoad, x: f64, z: f64, heading: f64) -> (f64, f64, f64) {
    let (s, c) = road.origin.heading.sin_cos();
    (
        road.origin.x + x * c + z * s,
        road.origin.y - x * s + z * c,
        heading + road.origin.heading,
    )
}

fn centre(road: &PlacedRoad) -> (f64, f64) {
    (
        f64::midpoint(road.start.x, road.end.x),
        f64::midpoint(road.start.y, road.end.y),
    )
}

fn of_kind(net: &PlacedNetwork, kind: PlacedKind) -> Vec<&PlacedRoad> {
    net.roads.iter().filter(|r| r.kind == kind).collect()
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// A horizontal through road at y = 500 with a crossing at x = 500, and a side road going north.
fn t_network(side_family: Family) -> Vec<Feature> {
    vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(2, side_family, &[2, 4], &[(500.0, 500.0), (500.0, 900.0)]),
    ]
}

#[test]
fn a_t_places_a_junction_and_a_side_road() {
    let net = place(&t_network(Family::Asf3));
    let junctions = of_kind(&net, PlacedKind::Junction);
    assert_eq!(junctions.len(), 1);
    let j = junctions[0];
    assert!(j.model.contains("kr_t_asf3_asf3"), "{}", j.model);
    assert!(dist(centre(j), (500.0, 500.0)) < 3.0, "{:?}", centre(j));
    assert!(of_kind(&net, PlacedKind::Piece).len() > 20);
    assert!(net.gaps.is_empty(), "{:?}", net.gaps);
    assert_eq!(net.joins_without_junction.len(), 0);
}

#[test]
fn a_side_road_starts_at_the_port() {
    let net = place(&t_network(Family::Asf3));
    let j = of_kind(&net, PlacedKind::Junction)[0];
    let cat = catalog();
    let model = cat.t_junction(Family::Asf3, Family::Asf3).unwrap();
    let port = &model.side_ports[0];
    let (px, py, ph) = world_port(j, port.x, port.z, port.heading);
    // the side road is the piece that starts at the port
    let side = net
        .roads
        .iter()
        .find(|r| r.kind == PlacedKind::Piece && dist((r.start.x, r.start.y), (px, py)) < 1e-3)
        .expect("no piece starts at the port");
    let turn = (side.start.heading - ph + std::f64::consts::PI)
        .rem_euclid(2.0 * std::f64::consts::PI)
        - std::f64::consts::PI;
    assert!(turn.abs() < 1e-6, "heading differs by {turn}");
    // and it heads away from the through road
    assert!(
        (side.end.y - 500.0).abs() > (side.start.y - 500.0).abs() - 1e-6
            || (side.end.x - 500.0).abs() > 0.0
    );
}

#[test]
fn a_crossing_places_an_x() {
    let net = place(&[
        feature(
            1,
            Family::City,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(
            2,
            Family::City,
            &[4, 2, 5],
            &[(500.0, 100.0), (500.0, 500.0), (500.0, 900.0)],
        ),
    ]);
    let junctions = of_kind(&net, PlacedKind::Junction);
    assert_eq!(junctions.len(), 1, "{:?}", net.joins_without_junction);
    assert!(junctions[0].model.contains("kr_x_city_city"));
    // both cross arms start at a port
    let starts = net
        .roads
        .iter()
        .filter(|r| {
            r.kind == PlacedKind::Piece && dist((r.start.x, r.start.y), (500.0, 500.0)) < 8.0
        })
        .count();
    assert!(starts >= 2, "{starts}");
}

#[test]
fn a_pair_without_a_model_overlays_the_roads() {
    // there is no gravel junction
    let net = place(&t_network(Family::Grav));
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    assert_eq!(net.joins_without_junction.len(), 0);
    assert_eq!(net.overlays.len(), 1);
    assert!(dist(net.overlays[0].at, (500.0, 500.0)) < 1.0);
    // the side road's cap fades onto the through road: its faded edge lies inside that road's band
    let grav_start = with_caps(&net, Family::Grav)
        .iter()
        .map(|r| {
            dist((r.start.x, r.start.y), (500.0, 500.0))
                .min(dist((r.end.x, r.end.y), (500.0, 500.0)))
        })
        .fold(f64::INFINITY, f64::min);
    assert!(
        grav_start <= half(Family::Grav),
        "the road comes {grav_start} m from the centre line, not onto it"
    );
    assert!(
        grav_start >= 0.5,
        "runs over the whole through road: {grav_start}"
    );
}

#[test]
fn a_street_ends_deep_on_a_road_of_the_same_grey() {
    // the street meets asphalt 1, whose surface looks like its own, at 50 degrees, so the T piece is refused and the
    // street ends under it with its cap: the cap's visible line goes to the middle of the band inside that road's
    // edge, (6 − 1) / 2 = 2.5 m from its centre line, where the half-faded part blends in
    let side = (
        500.0 + 400.0 * 50_f64.to_radians().cos(),
        500.0 + 400.0 * 50_f64.to_radians().sin(),
    );
    let net = place(&[
        feature(
            1,
            Family::Asf1,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(2, Family::City, &[2, 4], &[(500.0, 500.0), side]),
    ]);
    assert_eq!(net.overlays.len(), 1, "{:?}", net.overlays);
    let cap = of_kind(&net, PlacedKind::EndCap)
        .into_iter()
        .filter(|r| r.family == Family::City)
        .min_by(|a, b| dist(centre(a), (500.0, 500.0)).total_cmp(&dist(centre(b), (500.0, 500.0))))
        .expect("the street's cap");
    // the opaque edge is the end farther from the asphalt's centre line (y = 500)
    let (opaque, faded) = if cap.start.y > cap.end.y {
        (cap.start, cap.end)
    } else {
        (cap.end, cap.start)
    };
    let len = dist((opaque.x, opaque.y), (faded.x, faded.y));
    let t = cap_visible_m(Family::City) / len;
    let visible = opaque.y + t * (faded.y - opaque.y) - 500.0;
    assert!(
        (visible - 2.5).abs() < 0.3,
        "the street's visible end lies {visible} m from the centre line of the asphalt road"
    );
}

#[test]
fn a_street_ends_with_its_visible_line_on_the_asphalt_it_ends_on() {
    // the game has no T piece for an Asf3 road with a street side, so the street ends under the asphalt with its
    // cap. The cap is placed by the line at which its road fades out (1.97 m along it), which goes 0.5 m inside the
    // asphalt road's near edge: 3.0 m from its centre line, so the street looks connected to the road it ends on and
    // only the nearly transparent part of its cap lies over that road
    let net = place(&t_network(Family::City));
    assert_eq!(net.overlays.len(), 1);
    // positive to the north, the side the street comes from
    let from_line = |p: (f64, f64)| p.1 - 500.0;
    let cap = of_kind(&net, PlacedKind::EndCap)
        .into_iter()
        .filter(|r| r.family == Family::City)
        .min_by(|a, b| dist(centre(a), (500.0, 500.0)).total_cmp(&dist(centre(b), (500.0, 500.0))))
        .expect("the street's cap");
    let a = from_line((cap.start.x, cap.start.y));
    let b = from_line((cap.end.x, cap.end.y));
    let opaque = a.max(b);
    let faded = a.min(b);
    let visible = opaque - cap_visible_m(Family::City);
    let half = half(Family::Asf3);
    assert!(
        (visible - (half - CAP_VISIBLE_INSIDE_M)).abs() < 0.3,
        "the street's visible end lies {visible} m from the centre line of the asphalt road"
    );
    // the cap's opaque edge lies just off that road, its visible line on it
    assert!(opaque > half, "the opaque edge at {opaque} m");
    assert!(
        visible > 0.0 && visible <= half,
        "the visible end shows {visible} m from the centre line"
    );
    // the cap's fully faded end does not go past the far edge of the road it ends on
    assert!(faded >= -half, "{faded} m past the centre line");
    // and the whole cap is there, 6.25 m from its opaque edge to its faded one
    assert!((opaque - faded - 6.25).abs() < 0.05, "{}", opaque - faded);
}

#[test]
fn two_crossings_close_together_use_one_junction() {
    let net = place(&[
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3, 4],
            &[
                (100.0, 500.0),
                (500.0, 500.0),
                (506.0, 500.0),
                (900.0, 500.0),
            ],
        ),
        feature(2, Family::Asf3, &[2, 5], &[(500.0, 500.0), (500.0, 800.0)]),
        feature(3, Family::Asf3, &[3, 6], &[(506.0, 500.0), (506.0, 200.0)]),
    ]);
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 1);
    assert_eq!(net.overlays.len(), 1);
    // no through piece overlaps the junction by more than 2 m
    let j = of_kind(&net, PlacedKind::Junction)[0];
    let (lo, hi) = (j.start.x.min(j.end.x), j.start.x.max(j.end.x));
    for r in net.roads.iter().filter(|r| {
        r.kind == PlacedKind::Piece
            && (r.start.y - 500.0).abs() < 1.0
            && (r.end.y - 500.0).abs() < 1.0
    }) {
        let (a, b) = (r.start.x.min(r.end.x), r.start.x.max(r.end.x));
        let overlap = (hi.min(b) - lo.max(a)).max(0.0);
        assert!(overlap <= 2.0 + 1e-6, "{overlap} m over the junction");
    }
}

#[test]
fn dead_ends_have_end_caps() {
    let net = place(&[feature(
        1,
        Family::Asf3,
        &[1, 2],
        &[(100.0, 500.0), (500.0, 500.0)],
    )]);
    assert_eq!(of_kind(&net, PlacedKind::EndCap).len(), 2);
}

#[test]
fn a_clipped_end_has_no_cap_and_stays_inside_the_map() {
    let net = place(&[feature(
        1,
        Family::Asf3,
        &[-1, 5, -2],
        &[(13.0, 500.0), (300.0, 500.0), (1987.0, 500.0)],
    )]);
    assert_eq!(of_kind(&net, PlacedKind::EndCap).len(), 0);
    for r in &net.roads {
        for p in [r.start, r.end] {
            assert!(
                (0.0..=2000.0).contains(&p.x) && (0.0..=2000.0).contains(&p.y),
                "{p:?}"
            );
        }
    }
    assert_ne!(net.roads.len(), 0);
}

#[test]
fn a_side_road_between_two_through_roads_closes_or_reports_a_gap() {
    let net = place(&[
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 300.0), (500.0, 300.0), (900.0, 300.0)],
        ),
        feature(
            2,
            Family::Asf3,
            &[4, 5, 6],
            &[(100.0, 700.0), (500.0, 700.0), (900.0, 700.0)],
        ),
        feature(3, Family::City, &[2, 5], &[(500.0, 300.0), (500.0, 700.0)]),
    ]);
    let side = net
        .roads
        .iter()
        .filter(|r| r.family == Family::City && r.kind == PlacedKind::Piece)
        .count();
    assert!(side > 5);
    // either it closes (no gap reported) or the gap is reported against the side road
    for gap in &net.gaps {
        assert!(gap.stretch.starts_with("3:"), "{gap:?}");
    }
}

#[test]
fn a_tunnel_leaves_a_hole_and_is_reported() {
    let mut tunnel = feature(2, Family::Asf3, &[2, 3], &[(400.0, 500.0), (600.0, 500.0)]);
    if let FeatureKind::Road { tunnel: t, .. } = &mut tunnel.kind {
        *t = true;
    }
    let net = place(&[
        feature(1, Family::Asf3, &[1, 2], &[(100.0, 500.0), (400.0, 500.0)]),
        tunnel,
        feature(3, Family::Asf3, &[3, 4], &[(600.0, 500.0), (900.0, 500.0)]),
    ]);
    assert_eq!(net.tunnels_omitted.len(), 1);
    assert!(net.tunnels_omitted[0].0.starts_with("2:"));
    assert!(net.roads.iter().all(|r| !r.slot.stretch.starts_with("2:")));
    // the neighbours end in caps at the portals
    let caps = of_kind(&net, PlacedKind::EndCap);
    assert_eq!(caps.len(), 4, "two dead ends and two portals");
    assert!(
        net.roads
            .iter()
            .all(|r| !(r.start.x > 420.0 && r.end.x < 580.0))
    );
}

#[test]
fn a_ring_closes_on_itself() {
    let points: Vec<(f64, f64)> = (0..=60)
        .map(|i| {
            let a = f64::from(i) / 60.0 * std::f64::consts::TAU;
            (1000.0 + 150.0 * a.sin(), 1000.0 + 150.0 * a.cos())
        })
        .collect();
    let mut nodes: Vec<i64> = (1..=60).collect();
    nodes.push(1);
    let net = place(&[feature(1, Family::City, &nodes, &points)]);
    assert_eq!(of_kind(&net, PlacedKind::EndCap).len(), 0);
    let first = net.roads.first().unwrap();
    let last = net.roads.last().unwrap();
    let gap = dist((first.start.x, first.start.y), (last.end.x, last.end.y));
    assert!(
        gap < 0.6 || net.gaps.iter().any(|g| g.gap_m >= 0.5),
        "gap {gap}, reported {:?}",
        net.gaps
    );
}

fn slots(net: &PlacedNetwork) -> BTreeSet<(String, u32, String)> {
    net.roads
        .iter()
        .map(|r| (r.slot.stretch.clone(), r.slot.index, r.model.clone()))
        .collect()
}

#[test]
fn slots_do_not_change_when_a_stretch_is_walked_backwards() {
    let forward = t_network(Family::Asf3);
    let mut backward = forward.clone();
    for f in &mut backward {
        f.points.reverse();
        f.nodes.reverse();
    }
    let a = place(&forward);
    let b = place(&backward);
    // the same slots, with the same models (the pieces themselves may be laid from the other end)
    let (sa, sb) = (slots(&a), slots(&b));
    let ids = |s: &BTreeSet<(String, u32, String)>| {
        s.iter().map(|x| x.0.clone()).collect::<BTreeSet<_>>()
    };
    assert_eq!(ids(&sa), ids(&sb));
}

#[test]
fn a_changed_side_road_does_not_move_the_through_road() {
    let base = t_network(Family::Asf3);
    let mut changed = base.clone();
    changed[1].points = vec![(500.0, 500.0), (520.0, 700.0), (560.0, 900.0)];
    changed[1].nodes = vec![2, 7, 4];
    let a = place(&base);
    let b = place(&changed);
    let through = |n: &PlacedNetwork| -> Vec<(String, u32, [u64; 3])> {
        n.roads
            .iter()
            .filter(|r| r.slot.stretch.starts_with("1:"))
            .map(|r| {
                (
                    r.model.clone(),
                    r.slot.index,
                    [
                        r.origin.x.to_bits(),
                        r.origin.y.to_bits(),
                        r.origin.heading.to_bits(),
                    ],
                )
            })
            .collect()
    };
    assert_ne!(through(&a).len(), 0);
    assert_eq!(through(&a), through(&b));
}

#[test]
fn the_same_input_gives_the_same_network() {
    let a = place(&t_network(Family::Asf3));
    let b = place(&t_network(Family::Asf3));
    assert_eq!(a, b);
}

#[test]
fn chains_index_the_roads_in_driving_order() {
    let net = place(&t_network(Family::Asf3));
    for chain in &net.chains {
        assert_ne!(chain.len(), 0);
        for &i in chain {
            assert!(i < net.roads.len());
        }
    }
    let covered: usize = net.chains.iter().map(Vec::len).sum();
    assert_eq!(covered, net.roads.len());
}

fn bridge_feature(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let mut f = feature(way, Family::Asf3, nodes, points);
    if let FeatureKind::Road { bridge, .. } = &mut f.kind {
        *bridge = true;
    }
    f
}

/// A road with a bridge of the given length in the middle.
fn bridged(span: f64) -> Vec<Feature> {
    vec![
        feature(1, Family::Asf3, &[1, 2], &[(100.0, 500.0), (400.0, 500.0)]),
        bridge_feature(2, &[2, 3], &[(400.0, 500.0), (400.0 + span, 500.0)]),
        feature(
            3,
            Family::Asf3,
            &[3, 4],
            &[(400.0 + span, 500.0), (900.0, 500.0)],
        ),
    ]
}

#[test]
fn a_bridge_is_a_straight_run_of_bridge_models() {
    let net = place(&bridged(100.0));
    let bridges = of_kind(&net, PlacedKind::Bridge);
    // 100 m of 25 m models
    assert_eq!(bridges.len(), 4, "{:?}", net.warnings);
    for b in &bridges {
        assert!(b.model.contains("bridge_stone"), "{}", b.model);
        assert!((b.start.y - 500.0).abs() < 0.5 && (b.end.y - 500.0).abs() < 0.5);
    }
    for pair in bridges.windows(2) {
        assert!(
            dist(
                (pair[0].end.x, pair[0].end.y),
                (pair[1].start.x, pair[1].start.y)
            ) < 1e-6
        );
    }
    // the models cover the span
    assert!(
        (bridges[0].start.x - 400.0).abs() < 3.0,
        "{}",
        bridges[0].start.x
    );
    assert!(
        (bridges[3].end.x - 500.0).abs() < 3.0,
        "{}",
        bridges[3].end.x
    );
    // the slots count along the stretch
    assert!(bridges.iter().all(|b| b.slot.stretch.starts_with("2:")));
    let indices: Vec<u32> = bridges.iter().map(|b| b.slot.index).collect();
    assert_eq!(indices, vec![0, 1, 2, 3]);
}

/// The network of `features` with every OpenStreetMap bridge built from the part that fits it, as the build
/// does.
/// The network of `features` with the bridges fitted over a stream 2 m wide through the middle of the bridge (at
/// x = 403): a bridge with nothing underneath it is plain road (see [`choose`]), so the fixtures that want a part keep
/// water under it.
fn place_fitted(features: &[Feature]) -> PlacedNetwork {
    let catalog = synthetic_catalog();
    let (graph, _) = fit_bridges_with_water(
        &build_graph(features),
        &|site| choose(&catalog, site),
        &|_| 0.0,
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
    place_network(&graph, &catalog).unwrap()
}

#[test]
fn a_sixteen_metre_osm_bridge_is_built_from_the_model_it_fills() {
    let net = place_fitted(&bridged(16.0));
    let bridges = of_kind(&net, PlacedKind::Bridge);
    assert_eq!(bridges.len(), 1, "{:?}", net.warnings);
    // one 21.1 m concrete3, not the 25 m stone bridge, centred on the 16 m bridge
    let b = bridges[0];
    assert!(b.model.contains("bridge_concrete3"), "{}", b.model);
    assert!(
        (b.start.x - 397.45).abs() < 1.0 && (b.end.x - 418.55).abs() < 1.0,
        "{b:?}"
    );
}

#[test]
fn an_eight_metre_osm_bridge_is_one_model_grown_into_its_banks() {
    // the shortest model at least as long as the bridge, grown into the road on both sides, not a panel grid
    let net = place_fitted(&bridged(8.0));
    let bridges = of_kind(&net, PlacedKind::Bridge);
    assert_eq!(bridges.len(), 1, "{:?}", net.warnings);
    assert!(!bridges[0].model.contains("panel"), "{}", bridges[0].model);
    assert!(
        bridges[0].start.x < 400.0 && bridges[0].end.x > 408.0,
        "{:?}",
        bridges[0]
    );
    assert!((bridges[0].scale - 1.0).abs() < 1e-12);
}

#[test]
fn a_gravel_road_gets_a_wooden_bridge() {
    let mut features = bridged(100.0);
    for f in &mut features {
        if let FeatureKind::Road { family, .. } = &mut f.kind {
            *family = Family::Grav;
        }
    }
    let net = place(&features);
    let bridges = of_kind(&net, PlacedKind::Bridge);
    assert_ne!(bridges.len(), 0);
    assert!(
        bridges.iter().all(|b| b.model.contains("bridge_wood")),
        "{}",
        bridges[0].model
    );
    // the wooden models lie along x in their own frame and still follow the road
    assert!(bridges.iter().all(|b| (b.start.y - 500.0).abs() < 0.5));
}

/// `bridged(100.0)` with every road of `family`.
fn bridge_stretch(family: Family) -> Vec<Feature> {
    let mut features = bridged(100.0);
    for f in &mut features {
        if let FeatureKind::Road { family: fam, .. } = &mut f.kind {
            *fam = family;
        }
    }
    features
}

/// The synthetic catalog with only the given bridges: name, length, width, deck height.
fn place_with(bridges: &[(&str, f64, f64, f64)], features: &[Feature]) -> PlacedNetwork {
    let catalog = PieceCatalog::from_models(&synthetic_models_with_bridges(bridges)).unwrap();
    place_network(&build_graph(features), &catalog).unwrap()
}

#[test]
fn a_paved_road_gets_the_bridge_of_its_family() {
    // asf1 (12 m) gets the metal model, not scaled
    let net = place(&bridge_stretch(Family::Asf1));
    let bridges = of_kind(&net, PlacedKind::Bridge);
    assert_ne!(bridges.len(), 0);
    assert!(
        bridges.iter().all(|r| r.model.contains("bridge_metal_25")
            && r.width >= width(Family::Asf1)
            && (r.scale - 1.0).abs() < 1e-12),
        "{:?}",
        bridges[0]
    );
    assert!(net.warnings.is_empty(), "{:?}", net.warnings);
    // asf3 (7 m) is served by the longest of its models, the 9 m stone one
    let net = place(&bridge_stretch(Family::Asf3));
    assert!(
        of_kind(&net, PlacedKind::Bridge)
            .iter()
            .all(|r| r.model.contains("bridge_stone_25"))
    );
}

#[test]
fn a_bridge_more_than_a_metre_narrower_than_its_road_is_not_used_and_none_is_scaled() {
    // a 12 m road: a 9 m model is not used
    let wide = place_with(
        &[("bridge_metal_25", 25.0, 9.0, 7.9)],
        &bridge_stretch(Family::Asf1),
    );
    assert_eq!(of_kind(&wide, PlacedKind::Bridge).len(), 0);
    // an 11.2 m model is used as it is
    let fits = place_with(
        &[("bridge_metal_25", 25.0, 11.2, 7.9)],
        &bridge_stretch(Family::Asf1),
    );
    let bridges = of_kind(&fits, PlacedKind::Bridge);
    assert_ne!(bridges.len(), 0);
    assert!(bridges.iter().all(|r| (r.scale - 1.0).abs() < 1e-12));
    assert!(bridges.iter().all(|r| (r.width - 11.2).abs() < 1e-4));
    assert!(fits.warnings.is_empty(), "{:?}", fits.warnings);
    // a 3.5 m wooden model for a 6 m track is not used either, and there is nothing to warn about the scale
    let narrow = place_with(
        &[("bridge_wood_25", 30.0, 3.5, 0.05)],
        &bridge_stretch(Family::Grav),
    );
    assert_eq!(of_kind(&narrow, PlacedKind::Bridge).len(), 0);
    assert!(narrow.warnings.iter().all(|w| !w.contains("scaled")));
}

#[test]
fn tracks_get_wooden_bridges_and_paved_roads_do_not() {
    for (family, wooden) in [
        (Family::Grav, true),
        (Family::Mud, true),
        (Family::Asf1, false),
        (Family::Asf2, false),
        (Family::Asf3, false),
        (Family::City, false),
    ] {
        let net = place(&bridge_stretch(family));
        let bridges = of_kind(&net, PlacedKind::Bridge);
        assert!(!bridges.is_empty(), "{family:?}");
        assert!(
            bridges.iter().all(|r| r.model.contains("wood") == wooden),
            "{family:?}: {}",
            bridges[0].model
        );
    }
}

#[test]
fn bridges_meet_end_to_end() {
    let net = place_with(
        &[("bridge_metal_25", 25.0, 12.0, 7.9)],
        &bridge_stretch(Family::Asf1),
    );
    let bridges = of_kind(&net, PlacedKind::Bridge);
    for pair in bridges.windows(2) {
        assert!(
            dist(
                (pair[0].end.x, pair[0].end.y),
                (pair[1].start.x, pair[1].start.y)
            ) < 0.01
        );
    }
    // the model's own length: 100 m of 25 m pieces, four of them
    assert_eq!(bridges.len(), 4);
    let first = bridges[0];
    assert!((dist((first.start.x, first.start.y), (first.end.x, first.end.y)) - 25.0).abs() < 0.01);
}

#[test]
fn a_bridge_that_fits_is_not_scaled() {
    let net = place(&bridged(100.0));
    assert!(
        of_kind(&net, PlacedKind::Bridge)
            .iter()
            .all(|r| (r.scale - 1.0).abs() < 1e-12)
    );
}

#[test]
fn no_junction_sits_at_the_end_of_a_bridge() {
    let mut features = bridged(100.0);
    features.push(feature(
        9,
        Family::Asf3,
        &[2, 8],
        &[(400.0, 500.0), (400.0, 800.0)],
    ));
    let net = place(&features);
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    assert_eq!(net.overlays.len(), 1);
}

#[test]
fn an_edit_keeps_its_object_when_a_neighbouring_stretch_changes() {
    use naves_core::objects::{Override, Overrides, PinnedEdit, apply_overrides, road_objects};
    let base = t_network(Family::Asf3);
    let net = place(&base);
    let objects = road_objects(&net);
    let target = objects
        .iter()
        .find(|o| o.id.feature.starts_with("1:") && o.id.slot == 3)
        .unwrap();
    let overrides = Overrides {
        edits: vec![PinnedEdit {
            id: target.id.clone(),
            generated_model: target.model.clone(),
            generated_at: (target.x, target.y),
            generated_yaw: target.yaw,
            edit: Override::Moved {
                x: target.x + 1.0,
                y: target.y + 2.0,
                yaw: target.yaw,
            },
        }],
    };
    let mut changed = base.clone();
    changed[1].points = vec![(500.0, 500.0), (530.0, 700.0), (600.0, 900.0)];
    changed[1].nodes = vec![2, 7, 4];
    let after = road_objects(&place(&changed));
    let (placed, orphans, _) = apply_overrides(&after, &overrides);
    assert!(orphans.is_empty(), "{orphans:?}");
    assert!(
        placed
            .iter()
            .any(|p| p.id.as_ref() == Some(&target.id) && (p.x - (target.x + 1.0)).abs() < 1e-9)
    );
}

#[test]
fn a_bridge_model_without_a_usable_length_is_never_chosen() {
    // the catalog is untrusted input: a model whose ports coincide (length 0) or are not numbers must
    // neither loop forever nor divide by zero; the good model next to it is used
    for bad in [0.0, f64::NAN, f64::INFINITY] {
        let net = place_with(
            &[
                ("bridge_concrete3", bad, 8.0, 7.9),
                ("bridge_stone_25", 25.0, 12.0, 7.9),
            ],
            &bridged(100.0),
        );
        let bridges = of_kind(&net, PlacedKind::Bridge);
        assert!(!bridges.is_empty(), "length {bad}");
        assert!(
            bridges.iter().all(|b| b.model.contains("bridge_stone_25")),
            "length {bad}: {}",
            bridges[0].model
        );
    }
    // and if no model is usable, the bridge is left out
    let net = place_with(&[("bridge_stone_25", 0.0, 12.0, 7.9)], &bridged(100.0));
    assert_eq!(of_kind(&net, PlacedKind::Bridge).len(), 0);
}

fn assert_finite_bridges(net: &PlacedNetwork) {
    for b in of_kind(net, PlacedKind::Bridge) {
        assert!(b.scale.is_finite(), "{b:?}");
        assert!(b.start.y.is_finite() && b.end.y.is_finite(), "{b:?}");
        assert!(b.width.is_finite(), "{b:?}");
    }
}

#[test]
fn a_bridge_model_without_a_width_is_not_used() {
    // the ports of a catalog read from f32 points cannot give a width that is not a number, but they
    // can coincide
    let catalog = PieceCatalog::from_models(&synthetic_models_with_bridges(&[(
        "bridge_stone_25",
        25.0,
        0.0,
        7.9,
    )]))
    .unwrap();
    assert_eq!(bridge_for(&catalog, Family::Asf3).len(), 0);
    let net = place_network(&build_graph(&bridge_stretch(Family::Asf3)), &catalog).unwrap();
    assert_eq!(of_kind(&net, PlacedKind::Bridge).len(), 0);
    assert_finite_bridges(&net);
}

#[test]
fn a_road_width_that_is_not_a_number_still_gives_a_bridge() {
    use naves_core::catalog::PARTS_PREFIX;
    let mut models = synthetic_models_with_bridges(&[("bridge_stone_25", 25.0, 9.0, 7.9)]);
    for (path, m) in &mut models {
        if path.starts_with(PARTS_PREFIX) && path.contains("asf3") {
            for points in m.memory.values_mut() {
                for p in points {
                    p[0] = f32::NAN;
                }
            }
        }
    }
    let catalog = PieceCatalog::from_models(&models).unwrap();
    let models = bridge_for(&catalog, Family::Asf3);
    assert_eq!(models.len(), 1);
    assert!(models[0].width.is_finite());
}

#[test]
fn a_bridge_model_shorter_than_a_metre_is_not_used() {
    let catalog = PieceCatalog::from_models(&synthetic_models_with_bridges(&[(
        "bridge_stone_25",
        1e-9,
        9.0,
        7.9,
    )]))
    .unwrap();
    assert_eq!(bridge_for(&catalog, Family::Asf3).len(), 0);
    let net = place_network(&build_graph(&bridge_stretch(Family::Asf3)), &catalog).unwrap();
    assert_eq!(of_kind(&net, PlacedKind::Bridge).len(), 0);
}

/// The synthetic catalog with only the junction models whose file names are listed.
fn catalog_with_junctions(keep: &[&str]) -> PieceCatalog {
    let mut models = synthetic_models_with_bridges(&[("bridge_stone_25", 25.0, 9.0, 7.9)]);
    models.retain(|path, _| {
        let stem = path.rsplit('/').next().unwrap_or(path);
        !(stem.starts_with("kr_t_") || stem.starts_with("kr_x_"))
            || keep.iter().any(|k| stem == format!("{k}.p3d"))
    });
    PieceCatalog::from_models(&models).unwrap()
}

#[test]
fn an_x_crossing_uses_the_swapped_piece_when_only_that_exists() {
    let cat = catalog_with_junctions(&["kr_x_asf1_city"]);
    // a long City through road at y = 500, crossed by a short Asf1 road at x = 500
    let features = [
        feature(
            1,
            Family::City,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(
            2,
            Family::Asf1,
            &[4, 2, 5],
            &[(500.0, 300.0), (500.0, 500.0), (500.0, 700.0)],
        ),
    ];
    let net = place_network(&build_graph(&features), &cat).unwrap();
    let junctions = of_kind(&net, PlacedKind::Junction);
    assert_eq!(junctions.len(), 1, "{:?}", net.joins_without_junction);
    assert!(junctions[0].model.contains("kr_x_asf1_city"));
    assert_eq!(net.joins_without_junction.len(), 0);
    assert!(dist(centre(junctions[0]), (500.0, 500.0)) < 3.0);
    assert!(net.gaps.is_empty(), "{:?}", net.gaps);
    // both roads continue from the junction: pieces start within a few metres of its ports
    let at_port = |c: (f64, f64)| {
        net.roads.iter().any(|r| {
            r.kind == PlacedKind::Piece
                && (dist((r.start.x, r.start.y), c) < 1.0 || dist((r.end.x, r.end.y), c) < 1.0)
        })
    };
    for c in [
        (493.75, 500.0),
        (506.25, 500.0),
        (500.0, 493.75),
        (500.0, 506.25),
    ] {
        assert!(at_port(c), "no piece at {c:?}");
    }
}

#[test]
fn a_t_crossing_is_never_swapped() {
    let cat = catalog_with_junctions(&["kr_t_city_asf3"]);
    // Asf3 through road, City side road: the T the game has is the other way round
    let net = place_network(
        &build_graph(&t_network_of(Family::Asf3, Family::City)),
        &cat,
    )
    .unwrap();
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    assert_eq!(net.overlays.len(), 1);
}

fn t_network_of(through: Family, side: Family) -> Vec<Feature> {
    vec![
        feature(
            1,
            through,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(2, side, &[2, 4], &[(500.0, 500.0), (500.0, 900.0)]),
    ]
}

// ---- the T rule: a junction piece only where the roads meet the way it is built ----

/// A through road of `family` along y = 500 that turns by `kink` degrees at (500, 500), and a side road that
/// leaves there at `arm` degrees from the +x axis.
fn angled_t(family: Family, arm: f64, kink: f64) -> Vec<Feature> {
    let at = |deg: f64, len: f64| {
        (
            500.0 + len * deg.to_radians().cos(),
            500.0 + len * deg.to_radians().sin(),
        )
    };
    vec![
        feature(
            1,
            family,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), at(kink, 400.0)],
        ),
        feature(2, family, &[2, 4], &[(500.0, 500.0), at(arm, 400.0)]),
    ]
}

#[test]
fn an_arm_inside_the_window_keeps_its_piece() {
    for arm in [90.0, 72.0, 108.0] {
        let net = place(&angled_t(Family::Asf3, arm, 0.0));
        assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 1, "{arm}");
        assert!(net.junctions_refused.is_empty(), "{arm}");
    }
}

#[test]
fn an_arm_at_forty_five_degrees_is_overlaid_and_reported() {
    let net = place(&angled_t(Family::Asf3, 45.0, 0.0));
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    assert_eq!(net.overlays.len(), 1);
    assert_eq!(net.joins_without_junction.len(), 0);
    let [r] = net.junctions_refused.as_slice() else {
        panic!("{:?}", net.junctions_refused)
    };
    assert!(dist(r.at, (500.0, 500.0)) < 1e-6);
    assert_eq!(r.model, "kr_t_asf3_asf3.p3d");
    assert!(r.through.starts_with("1:") && r.sides.len() == 1 && r.sides[0].starts_with("2:"));
    assert!(
        (r.angles.arm_deg[0] - 45.0).abs() < 0.5 && r.angles.bend_deg < 0.5,
        "{r:?}"
    );
    // the side road ends with its family's cap, its faded edge on the through road
    assert!(
        of_kind(&net, PlacedKind::EndCap)
            .iter()
            .any(|c| dist(centre(c), (500.0, 500.0)) < 50.0)
    );
}

#[test]
fn a_square_arm_in_a_bend_is_overlaid_and_reported() {
    let net = place(&angled_t(Family::Asf3, 100.0, 20.0));
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    let r = &net.junctions_refused[0];
    assert!(
        (r.angles.bend_deg - 20.0).abs() < 0.5 && (r.angles.arm_deg[0] - 90.0).abs() < 0.5,
        "{r:?}"
    );
}

#[test]
fn an_x_with_one_arm_outside_the_window_gets_no_piece() {
    // the synthetic catalog has an X for a City crossing, not for two Asf3 roads
    let mut features = angled_t(Family::City, 90.0, 0.0);
    let far = |deg: f64| {
        (
            500.0 + 400.0 * deg.to_radians().cos(),
            500.0 + 400.0 * deg.to_radians().sin(),
        )
    };
    features.push(feature(
        3,
        Family::City,
        &[2, 5],
        &[(500.0, 500.0), far(315.0)],
    ));
    let net = place(&features);
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    assert_eq!(net.junctions_refused.len(), 1);
    assert_eq!(net.junctions_refused[0].angles.arm_deg.len(), 2);
    // square, it is an X as before
    *features.last_mut().unwrap() =
        feature(3, Family::City, &[2, 5], &[(500.0, 500.0), far(270.0)]);
    let net = place(&features);
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 1);
    assert_eq!(net.junctions_refused.len(), 0);
}

#[test]
fn a_higher_road_crossing_at_an_angle_interrupts_the_lower_one() {
    // the surfaces of `an_x_crossing_uses_the_swapped_piece_when_only_that_exists` (a City through road, an Asf1
    // road across it, `kr_x_asf1_city` the piece for the pair) with the Asf1 road turned to 45 degrees: the piece
    // is refused and the City chain, being the lower road, ends under the Asf1 edge on both sides as
    // `a_crossing_without_piece_interrupts_the_lower_road` asserts for a pair without a piece
    let at = |deg: f64| {
        (
            500.0 + 300.0 * deg.to_radians().cos(),
            500.0 + 300.0 * deg.to_radians().sin(),
        )
    };
    let net = place(&[
        feature(
            1,
            Family::City,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(
            2,
            Family::Asf1,
            &[4, 2, 5],
            &[at(225.0), (500.0, 500.0), at(45.0)],
        ),
    ]);
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    assert_eq!(net.overlays.len(), 1);
    assert_eq!(net.joins_without_junction.len(), 0);
    let [refused] = net.junctions_refused.as_slice() else {
        panic!("{:?}", net.junctions_refused)
    };
    let mut arms = refused.angles.arm_deg.clone();
    arms.sort_by(f64::total_cmp);
    assert!(
        (arms[0] - 45.0).abs() < 0.5 && (arms[1] - 135.0).abs() < 0.5,
        "{refused:?}"
    );
    // the City chain is in two parts
    let city_chains = net
        .chains
        .iter()
        .filter(|c| c.iter().any(|i| net.roads[*i].family == Family::City))
        .count();
    assert_eq!(city_chains, 2, "{:?}", net.chains);
    // and neither part crosses the Asf1 centre line (y = x through the crossing), except a cap's fully faded tail,
    // which goes on under the road it ends on; nothing passes that road's far edge
    let side = |p: (f64, f64)| (p.1 - p.0) / std::f64::consts::SQRT_2;
    // a cap's faded end stays on the Asf1 road; the run before it ends just off it, where the cap's opaque edge is
    let mut run_ends = [f64::MAX, f64::MAX];
    for r in with_caps(&net, Family::City) {
        let (a, b) = (side((r.start.x, r.start.y)), side((r.end.x, r.end.y)));
        assert!(a * b >= 0.0 || r.kind == PlacedKind::EndCap, "{r:?}");
        let near = a.abs().min(b.abs());
        if r.kind == PlacedKind::EndCap {
            if near < 20.0 {
                assert!(near <= half(Family::Asf1) + CAP_OVER_TOLERATED_M, "{r:?}");
            }
        } else {
            let i = usize::from(a + b > 0.0);
            run_ends[i] = run_ends[i].min(near);
        }
    }
    for near in run_ends {
        assert!(
            near <= cap_join_bound(Family::City, half(Family::Asf1)),
            "{near}"
        );
    }
    for north in [true, false] {
        let mut d: Vec<f64> = with_caps(&net, Family::City)
            .iter()
            .flat_map(|r| [(r.start.x, r.start.y), (r.end.x, r.end.y)])
            .filter(|p| (side(*p) > 0.0) == north)
            .map(|p| side(p).abs())
            .collect();
        d.sort_by(f64::total_cmp);
        assert!(
            d[0] > 0.0 && d[0] <= half(Family::Asf1) + 1e-6,
            "{north}: {d:?}"
        );
    }
}

#[test]
fn a_pair_without_a_piece_is_not_a_refused_piece() {
    let net = place(&t_network_of(Family::Grav, Family::Mud));
    assert!(net.junctions_refused.is_empty() && net.overlays.len() == 1);
}

#[test]
fn a_crossing_that_cannot_be_measured_keeps_its_piece() {
    // the side road has two points less than 1e-9 apart after its node and nothing else: the arm has no
    // direction, so nothing is measured and the piece is planned as it was
    let net = place(&[
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(2, Family::Asf3, &[2, 4], &[(500.0, 500.0), (500.0, 500.0)]),
    ]);
    assert_eq!(
        of_kind(&net, PlacedKind::Junction).len(),
        1,
        "{:?} / {:?}",
        net.overlays,
        net.junctions_refused
    );
    assert!(
        net.junctions_refused.is_empty(),
        "{:?}",
        net.junctions_refused
    );
}

/// `offset_ladder(40, 6)` (a network whose junctions are shifted) with one more side road that leaves the first
/// through road 200 m on, at 45 degrees.
fn ladder_with_an_angled_side() -> Vec<Feature> {
    let mut features = offset_ladder(40.0, 6.0);
    // the first through road gets a node 200 m on for the crossing the angled road makes
    let first = features.first_mut().unwrap();
    *first = feature(
        1,
        Family::Asf3,
        &[1, 2, 11, 3],
        &[
            (100.0, 300.0),
            (500.0, 300.0),
            (700.0, 300.0),
            (900.0, 300.0),
        ],
    );
    let at = |deg: f64, len: f64| {
        (
            700.0 + len * deg.to_radians().cos(),
            300.0 + len * deg.to_radians().sin(),
        )
    };
    features.push(feature(
        4,
        Family::Asf3,
        &[11, 12],
        &[(700.0, 300.0), at(315.0, 300.0)],
    ));
    features
}

#[test]
fn a_refused_piece_is_listed_once_whatever_the_shifts() {
    let features = ladder_with_an_angled_side();
    let net = place(&features);
    // the network is one in which a junction moved (so the placement ran more than one pass)
    assert!(
        ladder_offsets(&net, 40.0, 6.0).iter().any(|o| *o > 0.5),
        "no junction moved: {:?}",
        ladder_offsets(&net, 40.0, 6.0)
    );
    let refused: Vec<_> = net
        .junctions_refused
        .iter()
        .filter(|r| dist(r.at, (700.0, 300.0)) < 1e-6)
        .collect();
    assert_eq!(refused.len(), 1, "{:?}", net.junctions_refused);
    assert!(
        (refused[0].angles.arm_deg[0] - 45.0).abs() < 0.5,
        "{:?}",
        refused[0]
    );
    // and the same input gives the same list
    assert_eq!(place(&features), net);
}

#[test]
fn a_loop_at_a_crossing_is_measured_at_both_ends() {
    // a City road along y = 500, and a City side way that leaves the crossing at 45 degrees and comes back to it
    // from the south: both ends of the one closed stretch are arms of the crossing and both are measured
    let net = place(&[
        feature(
            1,
            Family::City,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(
            2,
            Family::City,
            &[2, 10, 11, 12, 13, 2],
            &[
                (500.0, 500.0),
                (600.0, 600.0),
                (400.0, 600.0),
                (400.0, 400.0),
                (500.0, 400.0),
                (500.0, 500.0),
            ],
        ),
    ]);
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    let [r] = net.junctions_refused.as_slice() else {
        panic!("{:?}", net.junctions_refused)
    };
    assert_eq!(r.angles.arm_deg.len(), 2, "{r:?}");
    // both arms are the two ends of the same stretch
    assert_eq!(r.sides.len(), 2);
    assert_eq!(r.sides[0], r.sides[1], "{r:?}");
    let mut arms = r.angles.arm_deg.clone();
    arms.sort_by(f64::total_cmp);
    assert!(
        (arms[0] - 45.0).abs() < 0.5 && (arms[1] - 90.0).abs() < 0.5,
        "{r:?}"
    );
}

// ---- the overlay rule: where no junction piece exists the lower road ends under the higher one ----

/// The pieces of a family, with the distance of their ends from the line y = 500.
fn south_north(net: &PlacedNetwork, family: Family) -> Vec<&PlacedRoad> {
    net.roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Piece && r.family == family)
        .collect()
}

fn half(family: Family) -> f64 {
    width(family) / 2.0
}

/// The pieces and the end caps of `family`: what a road of it is made of where it meets another one.
fn with_caps(net: &PlacedNetwork, family: Family) -> Vec<&PlacedRoad> {
    net.roads
        .iter()
        .filter(|r| matches!(r.kind, PlacedKind::Piece | PlacedKind::EndCap) && r.family == family)
        .collect()
}

/// The distances from the line y = 500 of the ends of the pieces and end caps of `family` that lie on one side of it,
/// nearest first: how close the road comes to that line, its cap's faded edge included.
fn ends_near_line(net: &PlacedNetwork, family: Family, north: bool) -> Vec<f64> {
    let mut d: Vec<f64> = with_caps(net, family)
        .iter()
        .flat_map(|r| [r.start.y, r.end.y])
        .filter(|y| (*y > 500.0) == north)
        .map(|y| (y - 500.0).abs())
        .collect();
    d.sort_by(f64::total_cmp);
    d
}

/// How far from the centre line of a road of half width `top_half` the opaque edge of a cap of `family` lies at most:
/// its visible line goes [`CAP_VISIBLE_INSIDE_M`] inside that road's near edge, and the opaque edge lies its visible
/// length further back, plus a step of the depth search.
fn cap_join_bound(family: Family, top_half: f64) -> f64 {
    top_half - CAP_VISIBLE_INSIDE_M + cap_visible_m(family) + 0.1
}

#[test]
fn a_mud_track_ends_under_the_edge_of_a_street() {
    // both directions: the track starts at the crossing, or ends there (the node ids decide)
    for nodes in [[2_i64, 4], [4, 2]] {
        let mut mud = [(500.0, 500.0), (500.0, 900.0)];
        if nodes[0] == 4 {
            mud.reverse();
        }
        let net = place(&[
            feature(
                1,
                Family::City,
                &[1, 2, 3],
                &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
            ),
            feature(2, Family::Mud, &nodes, &mud),
        ]);
        assert_eq!(net.joins_without_junction.len(), 0);
        assert_eq!(net.overlays.len(), 1);
        let nearest = ends_near_line(&net, Family::Mud, true)[0];
        assert!(
            nearest > 0.0 && nearest <= half(Family::City),
            "{nodes:?}: the track's cap ends {nearest} m from the City centre line"
        );
        // it ends with its cap, its faded edge on the street
        assert!(
            net.roads.iter().any(|r| r.kind == PlacedKind::EndCap
                && dist((r.start.x, r.start.y), (500.0, 500.0)) < 15.0),
            "{nodes:?}"
        );
    }
}

/// The exposure (see [`exposure`]) of the end of the `family` pieces nearest `crossing` (of those north of the line
/// y = 500, or south, if `north` is given), under a road along `top` of half width `top_half`.
fn end_exposure(
    net: &PlacedNetwork,
    family: Family,
    crossing: (f64, f64),
    north: Option<bool>,
    top: &[(f64, f64)],
    top_half: f64,
) -> f64 {
    let pose = south_north(net, family)
        .iter()
        .flat_map(|r| [r.start, r.end])
        .filter(|p| north.is_none_or(|n| (p.y > 500.0) == n))
        .min_by(|a, b| dist((a.x, a.y), crossing).total_cmp(&dist((b.x, b.y), crossing)))
        .unwrap();
    exposure(
        pose,
        half(family),
        &EndUnder {
            top: top.to_vec(),
            top_half,
            top_family: None,
            top_look: naves_core::catalog::RoadLook::Own,
        },
    )
}

/// A road of `top` along y = 500 (nodes 1, 2, 3, way `top_way`) and a road of `lower` that leaves the node at
/// (500, 500) at `deg` degrees from the east for 300 m (way `lower_way`). `forward` decides whether the second road
/// starts or ends at the node.
fn meeting(
    top: Family,
    top_way: i64,
    lower: Family,
    lower_way: i64,
    deg: f64,
    forward: bool,
) -> Vec<Feature> {
    let a = deg.to_radians();
    let mut points = vec![
        (500.0, 500.0),
        (500.0 + 300.0 * a.cos(), 500.0 + 300.0 * a.sin()),
    ];
    let mut nodes = vec![2_i64, 4];
    if !forward {
        points.reverse();
        nodes.reverse();
    }
    vec![
        feature(
            top_way,
            top,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(lower_way, lower, &nodes, &points),
    ]
}

const ALONG_Y_500: [(f64, f64); 2] = [(100.0, 500.0), (900.0, 500.0)];

#[test]
fn a_track_at_forty_five_degrees_ends_wholly_under_the_road() {
    // the old depth (1.75 m along the track) leaves the near corner 1.24 + 2.5·cos 45° = 3.0 m off the centre
    // line of the Asf3 road, past the limit of 2.5 m. A track without a cap (the maps end one with a cap, whose
    // faded edge is on the road anyway): this is the depth search of a square end
    let cat = catalog_without_caps(&[Family::Mud]);
    for forward in [true, false] {
        let net = place_in(
            &meeting(Family::Asf3, 1, Family::Mud, 2, 45.0, forward),
            &cat,
        );
        assert_eq!(net.overlays.len(), 1, "{forward}");
        let e = end_exposure(
            &net,
            Family::Mud,
            (500.0, 500.0),
            None,
            &ALONG_Y_500,
            half(Family::Asf3),
        );
        assert!(e < 1e-6, "{forward}: the end of the track shows by {e} m");
    }
}

#[test]
fn both_ends_of_an_interrupted_road_are_covered_at_forty_five_degrees() {
    // a Grav road crosses an Asf3 road at 45 degrees and is cut; either road may be the through road of the
    // crossing (the lower way id)
    let a = 45_f64.to_radians();
    // the interrupted Grav road without its caps: the depth search of its two square ends is what this is about
    let cat = catalog_without_caps(&[Family::Grav]);
    for grav_first in [true, false] {
        let (asf3_way, grav_way) = if grav_first { (2, 1) } else { (1, 2) };
        let net = place_in(
            &[
                feature(
                    asf3_way,
                    Family::Asf3,
                    &[1, 2, 3],
                    &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
                ),
                feature(
                    grav_way,
                    Family::Grav,
                    &[4, 2, 5],
                    &[
                        (500.0 - 300.0 * a.cos(), 500.0 - 300.0 * a.sin()),
                        (500.0, 500.0),
                        (500.0 + 300.0 * a.cos(), 500.0 + 300.0 * a.sin()),
                    ],
                ),
            ],
            &cat,
        );
        assert_eq!(net.overlays.len(), 1, "{grav_first}");
        for north in [true, false] {
            let e = end_exposure(
                &net,
                Family::Grav,
                (500.0, 500.0),
                Some(north),
                &ALONG_Y_500,
                half(Family::Asf3),
            );
            assert!(
                e < 1e-6,
                "{grav_first}, north {north}: the Grav end shows by {e} m"
            );
        }
    }
}

#[test]
fn a_higher_road_ending_on_a_lower_one_ends_wholly_on_it() {
    // an Asf3 road (it ranks above gravel) ends at 65 degrees on a Grav road that runs on: it lies on top, and its
    // end has to lie wholly on the Grav road. The old depth (1.5 m along it) leaves a corner 2.84 m off the Grav
    // centre line, past the limit of 2.0 m.
    let cat = catalog_without_caps(&[Family::Asf3]);
    for forward in [true, false] {
        let net = place_in(
            &meeting(Family::Grav, 1, Family::Asf3, 2, 65.0, forward),
            &cat,
        );
        assert_eq!(net.overlays.len(), 1, "{forward}");
        let e = end_exposure(
            &net,
            Family::Asf3,
            (500.0, 500.0),
            None,
            &ALONG_Y_500,
            half(Family::Grav),
        );
        assert!(
            e < 1e-6,
            "{forward}: the end of the Asf3 road shows by {e} m"
        );
    }
}

#[test]
fn a_track_ends_covered_under_a_bending_street() {
    // a regression guard: the street bends by 20 degrees at the node, the track meets its first leg square
    let bend = (900.0, 500.0 + 400.0 * 20_f64.to_radians().tan());
    let street = [(100.0, 500.0), (500.0, 500.0), bend];
    let cat = catalog_without_caps(&[Family::Mud]);
    for forward in [true, false] {
        let mut track = vec![(500.0, 500.0), (500.0, 800.0)];
        let mut nodes = vec![2_i64, 4];
        if !forward {
            track.reverse();
            nodes.reverse();
        }
        let net = place_in(
            &[
                feature(1, Family::City, &[1, 2, 3], &street),
                feature(2, Family::Mud, &nodes, &track),
            ],
            &cat,
        );
        assert_eq!(net.overlays.len(), 1, "{forward}");
        let e = end_exposure(
            &net,
            Family::Mud,
            (500.0, 500.0),
            None,
            &street,
            half(Family::City),
        );
        assert!(e < 1e-6, "{forward}: the end of the track shows by {e} m");
    }
}

#[test]
fn a_dirt_track_ends_a_metre_inside_another_at_right_angles() {
    // a regression guard for site 68: a track ends at right angles on a longer track, without its cap
    let cat = catalog_without_caps(&[Family::Mud]);
    for forward in [true, false] {
        let net = place_in(
            &meeting(Family::Mud, 1, Family::Mud, 2, 90.0, forward),
            &cat,
        );
        assert_eq!(net.overlays.len(), 1, "{forward}");
        // the end nearest the crossing that is not on the line y = 500 is the side track's
        let pose = south_north(&net, Family::Mud)
            .iter()
            .flat_map(|r| [r.start, r.end])
            .filter(|p| (p.y - 500.0).abs() > 1e-6)
            .min_by(|a, b| (a.y - 500.0).abs().total_cmp(&(b.y - 500.0).abs()))
            .unwrap();
        let e = exposure(
            pose,
            half(Family::Mud),
            &EndUnder {
                top: ALONG_Y_500.to_vec(),
                top_half: half(Family::Mud),
                top_family: None,
                top_look: naves_core::catalog::RoadLook::Own,
            },
        );
        assert!(e < 1e-6, "{forward}: the end of the track shows by {e} m");
    }
}

#[test]
fn a_track_meeting_a_track_at_twenty_degrees_reports_its_end() {
    // 2.5·cos 20° = 2.35 m of corner spread against a limit of 1.5 m: no depth hides the end. The maps' cap hides
    // it at that angle, which is why the track has none here
    let cat = catalog_without_caps(&[Family::Mud]);
    for forward in [true, false] {
        let net = place_in(
            &meeting(Family::Mud, 1, Family::Mud, 2, 20.0, forward),
            &cat,
        );
        assert_eq!(net.overlays.len(), 1, "{forward}");
        let [e] = net.ends_showing.as_slice() else {
            panic!("{forward}: {:?}", net.ends_showing)
        };
        // at best the end's centre lies on the centre line: the corners 2.35 m off it, 0.85 m past the limit
        assert!(
            e.shows_m > SHOWS_TOLERATED_M && e.shows_m < 1.5,
            "{forward}: {e:?}"
        );
        assert!((e.angle_deg - 20.0).abs() < 3.0, "{forward}: {e:?}");
        assert!(e.stretch.starts_with("2:"), "{forward}: {e:?}");
        // the track is still placed
        let pieces = net
            .roads
            .iter()
            .filter(|r| r.kind == PlacedKind::Piece && r.slot.stretch.starts_with("2:"))
            .count();
        assert!(pieces > 0, "{forward}");
    }
}

#[test]
fn a_covered_end_is_not_reported() {
    for forward in [true, false] {
        let net = place(&meeting(Family::Asf3, 1, Family::Mud, 2, 45.0, forward));
        assert!(
            net.ends_showing.is_empty(),
            "{forward}: {:?}",
            net.ends_showing
        );
    }
}

/// The nodes and points of a road that leaves `crossing` heading `deg` degrees clockwise from north and, going
/// back from there, turns with `radius` metres (negative: the other way) over `span` metres: the crossing first,
/// then `first`, `first + 1`, ... A curved approach is what makes the last pieces of a part miss the cut they are
/// fitted to, which is what the depth search is there for. A test that wants the road to end at the crossing
/// reverses the points and gives the last node the crossing's id.
fn curved_from(
    crossing: (f64, f64),
    deg: f64,
    radius: f64,
    span: f64,
    first: i64,
) -> (Vec<i64>, Vec<(f64, f64)>) {
    let h0 = deg.to_radians();
    let steps = 12_i32;
    let step = span / f64::from(steps);
    let mut points = vec![crossing];
    let mut p = crossing;
    for i in 1..=steps {
        let s = f64::from(i) * step;
        // the heading at the middle of the step, and the step back along the road: away from the crossing
        let h = h0 + (s - step / 2.0) / radius;
        p = (p.0 - step * h.sin(), p.1 - step * h.cos());
        points.push(p);
    }
    let nodes: Vec<i64> = (0..).take(points.len()).map(|i| first + i).collect();
    (nodes, points)
}

/// A road along y = 500 that bends at its middle node, which is `crossing_id`, by `bend` degrees (negative: the
/// second leg turns towards the north) and runs on for 400 m from there.
fn bending_top(bend: f64, crossing_id: i64) -> Vec<Feature> {
    let b = bend.to_radians();
    vec![feature(
        1,
        Family::Asf3,
        &[1, crossing_id, 3],
        &[
            (100.0, 500.0),
            (500.0, 500.0),
            (500.0 + 400.0 * b.cos(), 500.0 - 400.0 * b.sin()),
        ],
    )]
}

#[test]
fn an_end_that_arrives_on_a_curve_is_cut_where_it_hides() {
    // a Mud track (half 2.5) arrives on a 28 m curve and ends under an Asf3 road (half 3.5) at 31 degrees. Its last
    // pieces are arcs, so the free fit lands 1.3 m short of the cut the depth asked for, and the depths the search
    // used to try left the end showing by 0.76 m. The depth is searched on the line and the fit is closed onto the
    // cut: 0.015 m, which is within SHOWS_TOLERATED_M, so nothing is reported.
    let (mut nodes, mut points) = curved_from((500.0, 500.0), 55.0, 28.0, 30.0, 2);
    points.reverse();
    if let Some(node) = nodes.last_mut() {
        *node = 30;
    }
    let mut features = bending_top(0.0, 30);
    features.push(feature(2, Family::Mud, &nodes, &points));
    // without its cap: a square end that the depth search has to hide
    let net = place_in(&features, &catalog_without_caps(&[Family::Mud]));
    assert_eq!(net.overlays.len(), 1);
    assert!(net.ends_showing.is_empty(), "{:?}", net.ends_showing);
}

#[test]
fn an_end_that_no_depth_hides_shows_less_than_the_coarse_search_left() {
    // a Grav road (half 3.0) arrives on a 35 m curve and ends under an Asf3 road at 23 degrees: the corner spread
    // (2.76 m) is wider than the limit (2.5 m), so no depth hides it. The depths the search used to try left it
    // showing by 1.64 m; the searched depth and the fits around it leave 0.29 m, and the end is still reported.
    let (mut nodes, mut points) = curved_from((500.0, 500.0), 62.0, 35.0, 45.0, 2);
    points.reverse();
    if let Some(node) = nodes.last_mut() {
        *node = 30;
    }
    let mut features = bending_top(0.0, 30);
    features.push(feature(2, Family::Grav, &nodes, &points));
    // without its cap: a square end that no depth hides
    let net = place_in(&features, &catalog_without_caps(&[Family::Grav]));
    assert_eq!(net.overlays.len(), 1);
    let [e] = net.ends_showing.as_slice() else {
        panic!("{:?}", net.ends_showing)
    };
    assert!((e.shows_m - 0.29).abs() < 0.05, "{e:?}");
}

#[test]
fn a_start_on_a_curve_under_a_bending_road_is_cut_where_it_hides() {
    // the same on the other side of the crossing: the part starts under the road, at node 2, and the road above
    // bends by 30 degrees there. A Grav road meets the bend's second leg at 19 degrees, and its corners spread 2.76 m
    // against a limit of 2.5 m. The depths the search used to try stopped where it still showed by 0.18 m; the depth
    // searched on the line, in steps of 0.1 m, hides it (0.08 m, within SHOWS_TOLERATED_M).
    let (mut nodes, points) = curved_from((500.0, 500.0), 70.0, 60.0, 30.0, 3);
    if let Some(node) = nodes.first_mut() {
        *node = 2;
    }
    let mut features = bending_top(30.0, 2);
    features.push(feature(2, Family::Grav, &nodes, &points));
    // without its cap: a square start that the depth search has to hide
    let net = place_in(&features, &catalog_without_caps(&[Family::Grav]));
    assert_eq!(net.overlays.len(), 1);
    assert!(net.ends_showing.is_empty(), "{:?}", net.ends_showing);
}

#[test]
fn a_start_that_no_depth_hides_shows_less_than_the_coarse_search_left() {
    // the same crossing with a 22 m curve: the corner spread of the Grav road is too wide for any depth. The depths
    // the search used to try left it showing by 0.34 m; the searched one by 0.27 m, and it is still reported.
    let (mut nodes, points) = curved_from((500.0, 500.0), 75.0, 22.0, 30.0, 3);
    if let Some(node) = nodes.first_mut() {
        *node = 2;
    }
    let mut features = bending_top(30.0, 2);
    features.push(feature(2, Family::Grav, &nodes, &points));
    // without its cap: a square start that no depth hides
    let net = place_in(&features, &catalog_without_caps(&[Family::Grav]));
    assert_eq!(net.overlays.len(), 1);
    let [e] = net.ends_showing.as_slice() else {
        panic!("{:?}", net.ends_showing)
    };
    assert!((e.shows_m - 0.27).abs() < 0.06, "{e:?}");
}

/// A Grav road along y = 500 crossed by a Mud road along x = 500. `mud_first` gives the Mud road the lower
/// way id, so that it is the one the crossing makes a through road.
fn grav_mud_cross(mud_first: bool) -> Vec<Feature> {
    let (grav_way, mud_way) = if mud_first { (2, 1) } else { (1, 2) };
    vec![
        feature(
            grav_way,
            Family::Grav,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(
            mud_way,
            Family::Mud,
            &[4, 2, 5],
            &[(500.0, 100.0), (500.0, 500.0), (500.0, 900.0)],
        ),
    ]
}

#[test]
fn a_crossing_without_piece_interrupts_the_lower_road() {
    for mud_first in [false, true] {
        let net = place(&grav_mud_cross(mud_first));
        assert!(net.joins_without_junction.is_empty(), "{mud_first}");
        let mud_chains: Vec<&Vec<usize>> = net
            .chains
            .iter()
            .filter(|c| c.iter().any(|i| net.roads[*i].family == Family::Mud))
            .collect();
        assert_eq!(mud_chains.len(), 2, "{mud_first}: two parts");
        for r in south_north(&net, Family::Mud) {
            assert!(
                (r.start.y - 500.0) * (r.end.y - 500.0) >= 0.0,
                "{mud_first}: a Mud piece crosses the Grav centre line: {r:?}"
            );
        }
        for north in [false, true] {
            let nearest = ends_near_line(&net, Family::Mud, north)[0];
            assert!(
                nearest > 0.0 && nearest <= half(Family::Grav) + 1e-6,
                "{mud_first}: the Mud part ends {nearest} m from the Grav centre line"
            );
        }
        // the Grav road is the one that is not under anything
        let lower: Vec<&String> = net.overlays.iter().flat_map(|o| &o.lower).collect();
        assert!(
            !lower.is_empty()
                && lower
                    .iter()
                    .all(|id| id.contains("1:") || id.contains("2:"))
        );
    }
}

#[test]
fn a_road_that_ends_on_a_road_that_runs_on_lies_under_it() {
    // an Asf3 road runs on, a City road ends on it; the game has no T for this pair. The City road is the higher
    // ranked one (the overlay rank alone would put it on top): the road that runs on is on top instead.
    let net = place(&t_network_of(Family::Asf3, Family::City));
    assert_eq!(net.joins_without_junction.len(), 0);
    let asf3: Vec<&PlacedRoad> = south_north(&net, Family::Asf3);
    let asf3_chains = net
        .chains
        .iter()
        .filter(|c| c.iter().any(|i| net.roads[*i].family == Family::Asf3))
        .count();
    assert_eq!(asf3_chains, 1, "the Asf3 road is unbroken");
    for pair in asf3.windows(2) {
        assert!(
            dist(
                (pair[0].end.x, pair[0].end.y),
                (pair[1].start.x, pair[1].start.y)
            ) < 1e-6,
            "a gap in the Asf3 road"
        );
    }
    // the City road is the one that lies under, the Asf3 road is not lowered
    assert_eq!(net.overlays.len(), 1);
    assert!(
        net.overlays[0].lower.iter().all(|id| id.starts_with("2:")),
        "{:?}",
        net.overlays
    );
    assert_ne!(net.overlays[0].lower.len(), 0);
    // its cap's faded edge lies on the Asf3 road, only its opaque part off it, and nothing of it shows
    let nearest = ends_near_line(&net, Family::City, true)[0];
    assert!(
        nearest > 0.0 && nearest <= cap_join_bound(Family::City, half(Family::Asf3)),
        "the last City part ends {nearest} m from the Asf3 centre line"
    );
    assert!(
        !net.ends_showing.iter().any(|e| e.stretch.contains("2:")),
        "{:?}",
        net.ends_showing
    );
    // the City road ends with its cap where it ends on the Asf3 road
    assert!(net.roads.iter().any(|r| r.kind == PlacedKind::EndCap
        && r.family == Family::City
        && dist((r.start.x, r.start.y), (500.0, 500.0)) < 15.0));
}

#[test]
fn a_crossing_of_asf3_and_city_keeps_the_city_road_on_top() {
    // both roads run on (an X) and the game has no piece for this pair: the ranking decides, as it always did
    let net = place(&[
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(
            2,
            Family::City,
            &[4, 2, 5],
            &[(500.0, 100.0), (500.0, 500.0), (500.0, 900.0)],
        ),
    ]);
    assert_eq!(net.joins_without_junction.len(), 0);
    assert_ne!(net.overlays.len(), 0);
    // the Asf3 road is the lower one
    for o in &net.overlays {
        assert!(
            !o.lower.is_empty() && o.lower.iter().all(|id| id.starts_with("1:")),
            "{:?}",
            net.overlays
        );
    }
    // and it is cut under the City road's edge on both sides. A cap's fully faded tail goes on under the City road,
    // so that the road looks connected to it, but nothing of the Asf3 road passes that road's far edge
    let mut run_ends = [f64::MAX, f64::MAX];
    for r in with_caps(&net, Family::Asf3) {
        let crossing = (r.start.x - 500.0) * (r.end.x - 500.0) < 0.0;
        assert!(
            !crossing || r.kind == PlacedKind::EndCap,
            "an Asf3 part crosses the City centre line: {r:?}"
        );
        // a cap's faded end stays on the City road; the run before it ends just off it, where the cap's opaque
        // edge is
        let near = (r.start.x - 500.0).abs().min((r.end.x - 500.0).abs());
        if r.kind == PlacedKind::EndCap {
            if near < 20.0 {
                assert!(
                    near <= half(Family::City) + CAP_OVER_TOLERATED_M,
                    "an Asf3 cap ends {near:.2} m from the City centre line"
                );
            }
        } else {
            let i = usize::from(r.start.x + r.end.x > 1000.0);
            run_ends[i] = run_ends[i].min(near);
        }
    }
    for near in run_ends {
        assert!(
            near <= cap_join_bound(Family::Asf3, half(Family::City)),
            "{near}"
        );
    }
    for west in [true, false] {
        let nearest = with_caps(&net, Family::Asf3)
            .iter()
            .flat_map(|r| [r.start.x, r.end.x])
            .filter(|x| (*x < 500.0) == west)
            .map(|x| (x - 500.0).abs())
            .fold(f64::INFINITY, f64::min);
        assert!(
            nearest > 0.0 && nearest <= half(Family::City) + 1e-6,
            "{west}: the Asf3 road ends {nearest} m from the City centre line"
        );
    }
}

#[test]
fn a_lower_road_ending_on_a_higher_one_stays_under_it() {
    // a City road ends on an Asf2 road, the game has no T for this pair: the ending road is the lower one, as
    // before the rule was changed, and the road that runs on stays on top
    let net = place(&t_network_of(Family::Asf2, Family::City));
    assert_eq!(net.joins_without_junction.len(), 0);
    assert_eq!(net.overlays.len(), 1);
    assert!(
        net.overlays[0].lower.iter().all(|id| id.starts_with("2:")),
        "{:?}",
        net.overlays
    );
    assert_ne!(net.overlays[0].lower.len(), 0);
    let nearest = ends_near_line(&net, Family::City, true)[0];
    assert!(
        nearest > 0.0 && nearest <= cap_join_bound(Family::City, half(Family::Asf2)),
        "the last City piece ends {nearest} m from the Asf2 centre line"
    );
}

#[test]
fn equal_families_put_the_longer_road_on_top_of_a_crossing() {
    // two Grav roads that both run on (an X), no piece for them; the vertical one is longer
    let net = place(&[
        feature(
            1,
            Family::Grav,
            &[1, 2, 3],
            &[(350.0, 500.0), (500.0, 500.0), (650.0, 500.0)],
        ),
        feature(
            2,
            Family::Grav,
            &[4, 2, 5],
            &[(500.0, 100.0), (500.0, 500.0), (500.0, 1300.0)],
        ),
    ]);
    assert_ne!(net.overlays.len(), 0, "no overlay");
    // the short horizontal road is lower, the long vertical one on top
    for o in &net.overlays {
        assert!(
            !o.lower.is_empty() && o.lower.iter().all(|id| id.starts_with("1:")),
            "{:?}",
            net.overlays
        );
    }
    // and the other way round: the horizontal road is the longer one
    let net = place(&[
        feature(
            1,
            Family::Grav,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(
            2,
            Family::Grav,
            &[4, 2, 5],
            &[(500.0, 300.0), (500.0, 500.0), (500.0, 700.0)],
        ),
    ]);
    for o in &net.overlays {
        assert!(
            !o.lower.is_empty() && o.lower.iter().all(|id| id.starts_with("2:")),
            "{:?}",
            net.overlays
        );
    }
}

#[test]
fn a_stub_shorter_than_half_the_width_is_dropped_and_reported() {
    // a 1.5 m Mud stub from the crossing to a dead end, shorter than the cut in front of it
    let net = place(&[
        feature(
            1,
            Family::City,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(2, Family::Mud, &[2, 4], &[(500.0, 500.0), (500.0, 501.5)]),
    ]);
    assert_eq!(south_north(&net, Family::Mud).len(), 0);
    assert!(
        net.roads
            .iter()
            .all(|r| dist((r.start.x, r.start.y), (r.end.x, r.end.y)) > 1e-6),
        "a piece of no length"
    );
    assert!(
        net.warnings.iter().any(|w| w.contains("not placed")),
        "{:?}",
        net.warnings
    );
}

#[test]
fn an_end_under_a_road_never_passes_its_centre_line_at_an_angle() {
    // a Mud track arriving at a City street at about 27 degrees from the normal, in both directions of
    // the stretch, and a Mud road crossing a Grav road at that angle (two halves that must not overlap)
    // the length of the track decides where its last piece lands: many lengths
    for (nodes, length) in [[2_i64, 4], [4, 2]]
        .into_iter()
        .flat_map(|n| (0..6).map(move |k| (n, 12.0 + 6.1 * f64::from(k))))
    {
        let end = (500.0 + length * 0.45, 500.0 + length * 0.89);
        let mut mud = [(500.0, 500.0), end];
        if nodes[0] == 4 {
            mud.reverse();
        }
        let net = place(&[
            feature(
                1,
                Family::City,
                &[1, 2, 3],
                &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
            ),
            feature(2, Family::Mud, &nodes, &mud),
        ]);
        for r in south_north(&net, Family::Mud) {
            assert!(
                r.start.y > 500.0 && r.end.y > 500.0,
                "{nodes:?} {length}: {r:?}"
            );
        }
    }
    for mud_first in [false, true] {
        let (grav_way, mud_way) = if mud_first { (2, 1) } else { (1, 2) };
        let net = place(&[
            feature(
                grav_way,
                Family::Grav,
                &[1, 2, 3],
                &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
            ),
            feature(
                mud_way,
                Family::Mud,
                &[4, 2, 5],
                &[(300.0, 100.0), (500.0, 500.0), (700.0, 900.0)],
            ),
        ]);
        let mud = south_north(&net, Family::Mud);
        let (north, south): (Vec<&PlacedRoad>, Vec<&PlacedRoad>) =
            mud.into_iter().partition(|r| r.start.y > 500.0);
        assert!(!north.is_empty() && !south.is_empty());
        assert!(
            north.iter().all(|r| r.start.y > 500.0 && r.end.y > 500.0),
            "{mud_first}: a Mud piece passes the Grav centre line"
        );
        assert!(
            south.iter().all(|r| r.start.y < 500.0 && r.end.y < 500.0),
            "{mud_first}: a Mud piece passes the Grav centre line"
        );
    }
}

/// A roundabout of `radius` metres around (1000, 1000), 24 nodes, with a street leaving at each of the
/// given node indexes.
fn roundabout(radius: f64, family: Family, spokes: &[i64]) -> Vec<Feature> {
    let n = 24_i64;
    let at = |i: i64, r: f64| {
        let a = (i % n) as f64 / n as f64 * std::f64::consts::TAU;
        (1000.0 + r * a.sin(), 1000.0 + r * a.cos())
    };
    let nodes: Vec<i64> = (0..=n).map(|i| 100 + i % n).collect();
    let points: Vec<(f64, f64)> = (0..=n).map(|i| at(i, radius)).collect();
    let mut ring = feature(1, family, &nodes, &points);
    if let FeatureKind::Road { roundabout, .. } = &mut ring.kind {
        *roundabout = true;
    }
    let mut all = vec![ring];
    for (k, &i) in (0_i64..).zip(spokes) {
        all.push(feature(
            10 + k,
            Family::Asf3,
            &[100 + i, 500 + k],
            &[at(i, radius), at(i, radius + 80.0)],
        ));
    }
    all
}

#[test]
fn a_ring_is_placed_as_a_closed_loop() {
    let net = place(&roundabout(40.0, Family::City, &[0, 8, 16]));
    assert_eq!(net.rings.len(), 1);
    // the ring is one chain of its own: the one that is not a spoke
    let ring_chain = net
        .chains
        .iter()
        .find(|c| {
            c.iter()
                .all(|i| net.roads[*i].slot.stretch.starts_with("1:"))
        })
        .unwrap();
    let first = &net.roads[*ring_chain.first().unwrap()];
    let last = &net.roads[*ring_chain.last().unwrap()];
    let gap = dist((first.start.x, first.start.y), (last.end.x, last.end.y));
    assert!(
        gap < naves_core::roadfit::GAP_CLOSED_M,
        "the ring does not close: {gap} m, gaps {:?}",
        net.gaps
    );
    assert!(net.gaps.is_empty(), "{:?}", net.gaps);
    // a circle of 40 m is not cut into spoke-sized bits: no junction pieces on it
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    // the spokes end under the ring instead
    assert_eq!(net.overlays.len(), 3, "{:?}", net.overlays);
}

#[test]
fn joining_roads_do_not_cut_a_ring_even_when_they_outrank_it() {
    // an Asf1 spoke on a City ring: the ring still lies on top
    let mut features = roundabout(40.0, Family::City, &[0]);
    if let FeatureKind::Road { family, .. } = &mut features[1].kind {
        *family = Family::Asf1;
    }
    let net = place(&features);
    assert_eq!(net.rings.len(), 1);
    let o = &net.overlays[0];
    assert!(o.lower.iter().all(|id| !id.starts_with("1:")), "{o:?}");
    assert_eq!(o.lower.len(), 1);
}

#[test]
fn a_ring_smaller_than_the_tightest_arc_becomes_a_crossing() {
    // the tightest arc of the synthetic catalog turns on a radius of 10 m
    let c = catalog();
    let tightest = |f| c.tightest_arc(f);
    let features = roundabout(6.0, Family::City, &[0, 8, 16]);
    // placed as it is, the small ring stays a set of ordinary roads
    let as_roads = place(&features);
    assert_eq!(as_roads.rings.len(), 0);
    // collapsed first, as the build does: the three streets meet at one crossing at the centre
    let (graph, collapsed) = collapse_small_rings(&build_graph(&features), &tightest);
    assert_eq!(collapsed.len(), 1);
    assert!(graph.stretches.iter().all(|s| !s.roundabout));
    assert_eq!(graph.stretches.len(), 3);
    assert_eq!(graph.crossings.len(), 1);
    let crossing = &graph.crossings[0];
    assert!(dist(crossing.point, (1000.0, 1000.0)) < 0.5);
    assert_eq!(crossing.stretches.len(), 3);
    let net = place_network(&graph, &c).unwrap();
    assert_eq!(net.rings.len(), 0);
    // a junction piece where the game has one, else the overlay rule: never a heap
    assert!(
        !of_kind(&net, PlacedKind::Junction).is_empty()
            || !net.overlays.is_empty()
            || !net.joins_without_junction.is_empty()
    );
    // a ring that is big enough is left alone
    let (big, none) = collapse_small_rings(
        &build_graph(&roundabout(12.0, Family::City, &[0, 8, 16])),
        &tightest,
    );
    assert_eq!(none.len(), 0);
    assert!(big.stretches.iter().any(|s| s.roundabout));
    assert_eq!(place_network(&big, &c).unwrap().rings.len(), 1);
}

/// A road that ends in a loop through its own last node (a turning loop), as OSM draws it: one way from the
/// node where the loop closes, round a circle of `radius` m and back, then on to the far end of the road.
fn turning_loop(radius: f64, family: Family) -> Vec<Feature> {
    let n = 24_i64;
    let centre = (1000.0, 1000.0 + radius);
    let at = |i: i64| {
        let a = (i % n) as f64 / n as f64 * std::f64::consts::TAU;
        (centre.0 - radius * a.sin(), centre.1 - radius * a.cos())
    };
    let mut nodes: Vec<i64> = vec![2];
    let mut points = vec![at(0)];
    for i in 1..n {
        nodes.push(100 + i);
        points.push(at(i));
    }
    nodes.extend([2, 1]);
    points.extend([at(0), (1000.0, 900.0)]);
    vec![feature(1, family, &nodes, &points)]
}

#[test]
fn a_turning_loop_smaller_than_the_tightest_arc_is_merged_into_its_road() {
    let c = catalog();
    let tightest = |f| c.tightest_arc(f);
    let features = turning_loop(6.0, Family::City);
    assert_eq!(build_graph(&features).stretches.len(), 2);
    let (graph, collapsed) = collapse_small_rings(&build_graph(&features), &tightest);
    assert_eq!(collapsed.len(), 1, "{collapsed:?}");
    assert!(!collapsed[0].roundabout);
    assert!(dist(collapsed[0].centre, (1000.0, 1006.0)) < 0.5);
    // the loop goes, the road runs on to its centre and ends there
    assert_eq!(graph.stretches.len(), 1);
    let road = &graph.stretches[0];
    let ends = [*road.points.first().unwrap(), *road.points.last().unwrap()];
    assert!(
        ends.iter().any(|p| dist(*p, (1000.0, 1006.0)) < 0.5),
        "{ends:?}"
    );
    assert!(
        ends.iter().any(|p| dist(*p, (1000.0, 900.0)) < 0.5),
        "{ends:?}"
    );
    // placed, nothing ends under anything: no loop laid out at a larger arc with its end under the road
    let net = place_network(&graph, &c).unwrap();
    assert!(net.overlays.is_empty(), "{:?}", net.overlays);
    assert!(net.ends_showing.is_empty(), "{:?}", net.ends_showing);
    // a loop that can be laid out stays
    let (big, none) =
        collapse_small_rings(&build_graph(&turning_loop(30.0, Family::City)), &tightest);
    assert!(none.is_empty(), "{none:?}");
    assert_eq!(big.stretches.len(), 2);
}

#[test]
fn a_collapsed_ring_leaves_the_spokes_their_paved_metres() {
    let c = catalog();
    let mut features = roundabout(6.0, Family::City, &[0, 8, 16]);
    for f in &mut features {
        if let FeatureKind::Road { paving, .. } = &mut f.kind {
            *paving = Some(naves_core::lot::Paving::Paved);
        }
    }
    let (graph, collapsed) = collapse_small_rings(&build_graph(&features), &|f| c.tightest_arc(f));
    assert_eq!(collapsed.len(), 1);
    assert_eq!(graph.stretches.len(), 3);
    for s in &graph.stretches {
        let line: f64 = s.points.windows(2).map(|w| dist(w[0], w[1])).sum();
        assert!(
            (s.paved_m - line).abs() < 1e-6,
            "{}: {} of {line}",
            s.id,
            s.paved_m
        );
        assert!(s.unpaved_m.abs() < 1e-9);
    }
}

/// Two parallel through roads `dy` m apart with a side road between their junctions; the second junction
/// is `dx` m east of the first, so that the side road cannot always close between the ports where the
/// crossings are.
fn offset_ladder(dy: f64, dx: f64) -> Vec<Feature> {
    vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 300.0), (500.0, 300.0), (900.0, 300.0)],
        ),
        feature(
            2,
            Family::Asf3,
            &[4, 5, 6],
            &[
                (100.0, 300.0 + dy),
                (500.0 + dx, 300.0 + dy),
                (900.0, 300.0 + dy),
            ],
        ),
        feature(
            3,
            Family::Asf3,
            &[2, 5],
            &[(500.0, 300.0), (500.0 + dx, 300.0 + dy)],
        ),
    ]
}

/// How far each junction of the ladder sits from its own crossing, which is (500, 300) or (500 + dx, 300 + dy).
fn ladder_offsets(net: &PlacedNetwork, dy: f64, dx: f64) -> Vec<f64> {
    let crossings = [(500.0, 300.0), (500.0 + dx, 300.0 + dy)];
    of_kind(net, PlacedKind::Junction)
        .iter()
        .map(|j| {
            crossings
                .iter()
                .map(|c| dist(centre(j), *c))
                .fold(f64::MAX, f64::min)
        })
        .collect()
}

#[test]
fn a_side_road_that_cannot_close_closes_after_the_junction_moves() {
    let net = place(&offset_ladder(40.0, 6.0));
    assert!(net.gaps.is_empty(), "{:?}", net.gaps);
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 2);
    // the second junction moved one step (6.25 m) along its through road; the first stayed
    let mut offsets = ladder_offsets(&net, 40.0, 6.0);
    offsets.sort_by(f64::total_cmp);
    assert!(offsets[0] < 0.5, "{offsets:?}");
    assert!((offsets[1] - 6.25).abs() < 0.5, "{offsets:?}");
}

#[test]
fn the_shift_never_exceeds_25_m() {
    // some of these do not close at any position but move a junction by 25 m
    let mut moved_far = false;
    for (dy, dx) in [(35.0, 2.0), (40.0, 6.0), (50.0, 12.0), (30.0, 4.0)] {
        let net = place(&offset_ladder(dy, dx));
        for offset in ladder_offsets(&net, dy, dx) {
            // 25 m of shift and the 3 m tolerance of the junction
            assert!(offset <= 25.0 + 3.0, "dy {dy} dx {dx}: {offset}");
            moved_far |= offset > 15.0;
        }
    }
    assert!(moved_far, "no case moved a junction far");
}

/// The shifts are only kept if no through road misses a junction by more than before. This holds for
/// every ladder here with or without the repair (a through road ends at its goal, a fit to a goal on its own
/// line), so the test guards the invariant over moved junctions (the cases that move one are
/// `a_side_road_that_cannot_close_closes_after_the_junction_moves` and `the_shift_never_exceeds_25_m`); the
/// rule itself is covered by `a_junction_whose_through_gap_grows_loses_its_shift` in `roadplace.rs`.
#[test]
fn the_through_road_gaps_do_not_get_worse() {
    for (dy, dx) in [(30.0, 4.0), (40.0, 6.0), (50.0, 8.0), (35.0, 12.0)] {
        let net = place(&offset_ladder(dy, dx));
        for gap in &net.gaps {
            assert!(gap.stretch.starts_with("3:"), "dy {dy} dx {dx}: {gap:?}");
        }
    }
}

#[test]
fn the_same_network_gives_the_same_shift() {
    let a = place(&offset_ladder(35.0, 8.0));
    let b = place(&offset_ladder(35.0, 8.0));
    assert_eq!(a, b);
    // and the network is one in which a junction moved
    assert!(
        ladder_offsets(&a, 35.0, 8.0).iter().any(|o| *o > 15.0),
        "no junction moved"
    );
}

/// Two ladders on the same through roads `gap` m apart: four junctions, two on each through road.
fn double_ladder(gap: f64, dx: f64) -> Vec<Feature> {
    vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 7, 3],
            &[
                (100.0, 300.0),
                (500.0, 300.0),
                (500.0 + gap, 300.0),
                (900.0, 300.0),
            ],
        ),
        feature(
            2,
            Family::Asf3,
            &[4, 5, 8, 6],
            &[
                (100.0, 340.0),
                (500.0 + dx, 340.0),
                (500.0 + gap + dx, 340.0),
                (900.0, 340.0),
            ],
        ),
        feature(
            3,
            Family::Asf3,
            &[2, 5],
            &[(500.0, 300.0), (500.0 + dx, 340.0)],
        ),
        feature(
            4,
            Family::Asf3,
            &[7, 8],
            &[(500.0 + gap, 300.0), (500.0 + gap + dx, 340.0)],
        ),
    ]
}

#[test]
fn a_shifted_junction_never_reaches_or_passes_its_neighbour() {
    let mut moved = false;
    for gap in [13.0, 15.0, 20.0, 26.0] {
        for dx in [6.0, 8.0, 12.0] {
            let net = place(&double_ladder(gap, dx));
            for y in [300.0, 340.0] {
                let mut xs: Vec<f64> = of_kind(&net, PlacedKind::Junction)
                    .iter()
                    .map(|j| centre(j))
                    .filter(|c| (c.1 - y).abs() < 1.0)
                    .map(|c| c.0)
                    .collect();
                xs.sort_by(f64::total_cmp);
                assert_eq!(xs.len(), 2, "gap {gap} dx {dx} y {y}: {xs:?}");
                // the junctions stay in the order of their crossings and one junction length apart
                assert!(xs[1] - xs[0] >= 12.0, "gap {gap} dx {dx} y {y}: {xs:?}");
                let crossings = if y < 320.0 {
                    [500.0, 500.0 + gap]
                } else {
                    [500.0 + dx, 500.0 + gap + dx]
                };
                moved |= (xs[0] - crossings[0]).abs() > 3.5 || (xs[1] - crossings[1]).abs() > 3.5;
            }
        }
    }
    assert!(moved, "no case moved a junction");
}

/// A road with a bend of 40 m sideways in the 100 m before a bridge over a river, and a bend after it.
fn bent_river_crossing() -> Vec<Feature> {
    vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 500.0), (300.0, 500.0), (400.0, 540.0)],
        ),
        bridge_feature(2, &[3, 4], &[(400.0, 540.0), (500.0, 540.0)]),
        feature(
            3,
            Family::Asf3,
            &[4, 5, 6],
            &[(500.0, 540.0), (600.0, 540.0), (700.0, 500.0)],
        ),
    ]
}

/// The pose of the road piece that ends nearest to `at`, or starts nearest to it when `ends` is false.
fn nearest_piece_pose(net: &PlacedNetwork, at: (f64, f64), ends: bool) -> (f64, f64, f64) {
    net.roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Piece)
        .map(|r| if ends { r.end } else { r.start })
        .map(|p| (p.x, p.y, p.heading))
        .min_by(|a, b| dist((a.0, a.1), at).total_cmp(&dist((b.0, b.1), at)))
        .unwrap()
}

#[test]
fn both_approaches_meet_the_deck_ports() {
    let net = place(&bent_river_crossing());
    let bridges = of_kind(&net, PlacedKind::Bridge);
    assert!(!bridges.is_empty(), "{:?}", net.warnings);
    let (first, last) = (bridges[0], bridges[bridges.len() - 1]);
    let before = nearest_piece_pose(&net, (first.start.x, first.start.y), true);
    let after = nearest_piece_pose(&net, (last.end.x, last.end.y), false);
    for (what, piece, deck) in [("before", before, first.start), ("after", after, last.end)] {
        let gap = dist((piece.0, piece.1), (deck.x, deck.y));
        let kink = (piece.2 - deck.heading + std::f64::consts::PI)
            .rem_euclid(std::f64::consts::TAU)
            - std::f64::consts::PI;
        assert!(gap <= 0.10, "{what}: gap {gap}");
        assert!(kink.to_degrees().abs() <= 1.0, "{what}: kink {kink}");
    }
    // and the deck lies on its OSM line: the sideways offset of its ends is small
    assert!((first.start.y - 540.0).abs() < 0.5, "{}", first.start.y);
    assert!((last.end.y - 540.0).abs() < 0.5, "{}", last.end.y);
}

/// A road that bends `dy` metres sideways in the 100 m before a 100 m bridge, and back after it.
fn river_crossing_with_bend(dy: f64) -> Vec<Feature> {
    let y = 500.0 + dy;
    vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 500.0), (300.0, 500.0), (400.0, y)],
        ),
        bridge_feature(2, &[3, 4], &[(400.0, y), (500.0, y)]),
        feature(
            3,
            Family::Asf3,
            &[4, 5, 6],
            &[(500.0, y), (600.0, y), (700.0, 500.0)],
        ),
    ]
}

/// The line of a bridge puts its ends on the banks: a deck that slides along it to let the approach close
/// moves one end towards the gap and the other onto the ground beyond (research 9.6). It may slide by a
/// fraction of a model's length, not by metres; the approach still meets it.
#[test]
fn a_deck_stays_where_its_line_puts_it() {
    for dy in [4.0, 8.0, 16.0, 32.0, 40.0, 60.0] {
        let net = place(&river_crossing_with_bend(dy));
        let bridges = of_kind(&net, PlacedKind::Bridge);
        assert!(!bridges.is_empty(), "dy {dy}: {:?}", net.warnings);
        let first = bridges[0];
        assert!(
            (first.start.x - 400.0).abs() <= 2.5 + 1e-6,
            "dy {dy}: the deck starts at x {:.2}, its line at 400",
            first.start.x
        );
        let before = nearest_piece_pose(&net, (first.start.x, first.start.y), true);
        let gap = dist((before.0, before.1), (first.start.x, first.start.y));
        let kink = (before.2 - first.start.heading + std::f64::consts::PI)
            .rem_euclid(std::f64::consts::TAU)
            - std::f64::consts::PI;
        assert!(gap <= 0.10, "dy {dy}: gap {gap}");
        assert!(kink.to_degrees().abs() <= 1.0, "dy {dy}: kink {kink}");
    }
}

/// A road that arrives from the west along the tangent of a 100 m bridge on an arc of `arc_deg` degrees to the
/// north, and leaves along its tangent: the chord of the bridge is `arc_deg / 2` off the road on both ends.
fn bridge_on_a_curve(arc_deg: f64) -> (Vec<Feature>, (f64, f64)) {
    let a = arc_deg.to_radians();
    let r = 100.0 / a;
    let pt = |phi: f64| (400.0 + r * phi.sin(), 500.0 + r * (1.0 - phi.cos()));
    let bridge: Vec<(f64, f64)> = (0..=8).map(|k| pt(a * f64::from(k) / 8.0)).collect();
    let end = pt(a);
    let ids: Vec<i64> = (3..=11).collect();
    let on = |d: f64| (end.0 + d * a.cos(), end.1 + d * a.sin());
    let features = vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 500.0), (250.0, 500.0), (400.0, 500.0)],
        ),
        bridge_feature(2, &ids, &bridge),
        feature(3, Family::Asf3, &[11, 12, 13], &[end, on(100.0), on(200.0)]),
    ];
    (features, (400.0, 500.0))
}

/// A road that turns into a bridge on a curve arrives a few degrees off the bridge's chord. Turning it onto the
/// chord takes a tight turn right before the deck and a slide of the deck (research 9.6): the deck keeps its
/// place and follows the road instead, and the road still meets it.
#[test]
fn a_deck_on_a_curve_keeps_its_place_and_follows_its_road() {
    let (features, start) = bridge_on_a_curve(20.0);
    let net = place(&features);
    let bridges = of_kind(&net, PlacedKind::Bridge);
    assert!(!bridges.is_empty(), "{:?}", net.warnings);
    let first = bridges[0];
    let moved = dist((first.start.x, first.start.y), start);
    assert!(
        moved <= 0.10,
        "the deck starts {moved:.2} m from its line's start ({:.2}, {:.2})",
        first.start.x,
        first.start.y
    );
    let before = nearest_piece_pose(&net, (first.start.x, first.start.y), true);
    let gap = dist((before.0, before.1), (first.start.x, first.start.y));
    let kink = (before.2 - first.start.heading + std::f64::consts::PI)
        .rem_euclid(std::f64::consts::TAU)
        - std::f64::consts::PI;
    assert!(gap <= 0.10, "gap {gap}");
    assert!(kink.to_degrees().abs() <= 1.0, "kink {kink}");
}

/// A U-turn of radius 6 m, then a straight to the west, as one way.
const R: f64 = 6.0;

fn hairpin_way() -> Vec<Feature> {
    let mut points: Vec<(f64, f64)> = (0..=18)
        .map(|i| {
            let t = f64::from(i) * 10.0_f64.to_radians();
            (300.0 + R * t.sin(), 300.0 + R - R * t.cos())
        })
        .collect();
    points.extend((1..=16).map(|i| (300.0 - 10.0 * f64::from(i), 300.0 + 2.0 * R)));
    let nodes: Vec<i64> = (1..).take(points.len()).collect();
    vec![feature(1, Family::Asf3, &nodes, &points)]
}

#[test]
fn a_dip_bridge_after_a_hairpin_closes_on_its_approach() {
    // What broke the Kehlsteinstrasse loop was a deck not joined to its road. A U tighter than any piece
    // of the catalog can follow leaves the road itself off its line for a while, so the decks may not be
    // held to the line more strictly than the road that arrives at them: close to the road's end (gap and
    // kink), and no further from the line than that end plus 1 m. Far enough past the U the road is back
    // on the line and the decks must lie on it.
    let u_end = R * std::f64::consts::PI;
    // 12 m of slack move a span that starts 2 m before the U ends clear of it: decks
    assert_ne!(
        hairpin_dip_placed(u_end + 10.4, u_end + 35.6, None),
        0,
        "the deck branch must run"
    );
    // a span about 80 m past the U
    assert_ne!(
        hairpin_dip_placed(u_end + 80.4, u_end + 105.6, Some(1.0)),
        0
    );
    // 11 m of slack do not leave the bend: filled
    assert_eq!(hairpin_dip_placed(u_end + 6.0, u_end + 34.0, None), 0);
}

/// Places the hairpin way with the decision for a dip from `from_m` to `to_m`, checks the decks and what
/// is before them, and returns the number of decks.
fn hairpin_dip_placed(from_m: f64, to_m: f64, joint_limit: Option<f64>) -> usize {
    let catalog = catalog();
    let graph = build_graph(&hairpin_way());
    let dip = Dip {
        stretch: 0,
        from_m,
        to_m,
        depth_m: 12.0,
        over_water: false,
        at: (270.0, 300.0 + 2.0 * R),
    };
    let (action, span) = decide(&dip, &graph, Some(25.0));
    let graph = if let Some(span) = &span {
        with_bridge_spans(&graph, std::slice::from_ref(span))
    } else {
        assert_eq!(action, DipAction::Fill);
        graph
    };
    let net = place_network(&graph, &catalog).unwrap();
    let ways = hairpin_way();
    let line = &ways.first().unwrap().points;
    let off_line = |p: (f64, f64)| {
        line.windows(2)
            .filter_map(|w| {
                let &[a, b] = w else { return None };
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let t =
                    (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                Some((p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy))
            })
            .fold(f64::MAX, f64::min)
    };
    let bridges = of_kind(&net, PlacedKind::Bridge);
    if let Some(first) = bridges.first() {
        let before = net
            .roads
            .iter()
            .filter(|r| r.kind == PlacedKind::Piece)
            .map(|r| (dist((r.end.x, r.end.y), (first.start.x, first.start.y)), r))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        assert!(before.0 <= GAP_CLOSED_M, "gap {} m", before.0);
        let turn = (before.1.end.heading - first.start.heading)
            .to_degrees()
            .rem_euclid(360.0);
        assert!(turn.min(360.0 - turn) <= KINK_TOLERATED_DEG, "kink {turn}");
        let limit = joint_limit.unwrap_or_else(|| off_line((before.1.end.x, before.1.end.y)) + 1.0);
        for b in &bridges {
            assert!(off_line((b.start.x, b.start.y)) <= limit, "{:?}", b.start);
            assert!(off_line((b.end.x, b.end.y)) <= limit, "{:?}", b.end);
        }
    }
    bridges.len()
}

#[test]
fn a_gap_in_a_later_run_names_its_own_stretch() {
    // a road, a tunnel, a road with a sharp bend and a bridge: the approach to the bridge is the
    // second run of the chain, its link number there is not the one in the chain
    let mut tunnel = feature(2, Family::Asf3, &[2, 3], &[(400.0, 500.0), (450.0, 500.0)]);
    if let FeatureKind::Road { tunnel: t, .. } = &mut tunnel.kind {
        *t = true;
    }
    let net = place(&[
        feature(1, Family::Asf3, &[1, 2], &[(100.0, 500.0), (400.0, 500.0)]),
        tunnel,
        feature(3, Family::Asf3, &[3, 4], &[(450.0, 500.0), (500.0, 500.0)]),
        bridge_feature(4, &[4, 5], &[(500.0, 500.0), (500.0, 560.0)]),
        feature(5, Family::Asf3, &[5, 6], &[(500.0, 560.0), (700.0, 560.0)]),
    ]);
    assert!(!net.gaps.is_empty(), "{:?}", net.warnings);
    for gap in &net.gaps {
        assert!(
            gap.stretch.starts_with("3:") || gap.stretch.starts_with("4:"),
            "{gap:?}"
        );
    }
}

#[test]
fn two_higher_roads_leaving_on_one_side_do_not_cut_the_lower_road() {
    // a Mud road along y = 500 with two Grav roads that leave its node to the same side (a fork)
    let net = place(&[
        feature(
            1,
            Family::Mud,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(2, Family::Grav, &[2, 4], &[(500.0, 500.0), (700.0, 900.0)]),
        feature(3, Family::Grav, &[2, 5], &[(500.0, 500.0), (300.0, 900.0)]),
    ]);
    let mud_chains = net
        .chains
        .iter()
        .filter(|c| c.iter().any(|i| net.roads[*i].family == Family::Mud))
        .count();
    assert_eq!(mud_chains, 1, "the Mud road is not cut");
    let pieces = south_north(&net, Family::Mud);
    for pair in pieces.windows(2) {
        assert!(
            dist(
                (pair[0].end.x, pair[0].end.y),
                (pair[1].start.x, pair[1].start.y)
            ) < 1e-6,
            "a hole in the Mud road"
        );
    }
}

#[test]
fn a_roundabout_stays_only_above_the_keep_radius_and_the_tightest_arc() {
    use naves_core::roadnet::ROUNDABOUT_KEEP_M;
    assert!((ROUNDABOUT_KEEP_M - 10.0).abs() < 1e-9);
    let ring = |radius: f64, arc: f64| {
        let tightest = move |_| Some(arc);
        collapse_small_rings(
            &build_graph(&roundabout(radius, Family::City, &[0, 8, 16])),
            &tightest,
        )
    };
    // 9 m, the family's tightest arc is 8 m: below the keep radius, collapsed and reported
    let (graph, collapsed) = ring(9.0, 8.0);
    assert_eq!(collapsed.len(), 1);
    assert!((collapsed[0].radius - 9.0).abs() < 0.5);
    assert!(graph.stretches.iter().all(|s| !s.roundabout));
    // 12 m, tightest arc 8 m: stays
    let (graph, collapsed) = ring(12.0, 8.0);
    assert_eq!(collapsed.len(), 0);
    assert!(graph.stretches.iter().any(|s| s.roundabout));
    // 12 m, but the arc needs 14 m: collapsed as before
    let (_, collapsed) = ring(12.0, 14.0);
    assert_eq!(collapsed.len(), 1);
    // a family without an arc: any ring is collapsed, as before
    let (_, collapsed) = collapse_small_rings(
        &build_graph(&roundabout(12.0, Family::City, &[0, 8, 16])),
        &|_| None,
    );
    assert_eq!(collapsed.len(), 1);
}

/// A through road with junctions at three places and a turn of 135 degrees 0.75 m behind the exit port of the first
/// one, so that no piece gets forward on the part after it.
fn corner_behind_a_junction() -> Vec<Feature> {
    vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 5, 3, 4, 6],
            &[
                (0.0, 500.0),
                (300.0, 500.0),
                (306.25, 500.0),
                (205.0, 600.0),
                (105.0, 700.0),
                (5.0, 800.0),
            ],
        ),
        feature(2, Family::Asf3, &[2, 7], &[(300.0, 500.0), (300.0, 200.0)]),
        feature(3, Family::Asf3, &[3, 8], &[(205.0, 600.0), (305.0, 700.0)]),
        feature(4, Family::Asf3, &[4, 9], &[(105.0, 700.0), (205.0, 800.0)]),
    ]
}

#[test]
fn a_part_that_cannot_be_fitted_does_not_take_the_rest_of_its_road_with_it() {
    let net = place(&corner_behind_a_junction());
    // the part after the first junction misses and says so, once; before the change the parts after it started
    // from the same stale pose and all three reported gaps measured from it
    let gaps: Vec<_> = net
        .gaps
        .iter()
        .filter(|g| g.stretch.starts_with("1:"))
        .collect();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!(gaps[0].stretch, "1:2-3");
    // the later parts are placed from where they have to start: their junctions and their pieces are there
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 3);
    for later in ["1:3-4", "1:4-6"] {
        let pieces = net
            .roads
            .iter()
            .filter(|r| r.kind == PlacedKind::Piece && r.slot.stretch == later)
            .count();
        assert!(pieces > 5, "{later} has {pieces} pieces");
    }
}

/// A T whose side road turns back on itself 5 m after the crossing, `reach` metres long in all.
fn side_road_that_turns_back(end: (f64, f64)) -> Vec<Feature> {
    vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(
            2,
            Family::Asf3,
            &[2, 4, 5],
            &[(500.0, 500.0), (500.0, 505.0), end],
        ),
    ]
}

#[test]
fn a_side_road_that_turns_back_is_overlaid_and_reported() {
    // the road leaves the crossing north and runs back on itself at 135 degrees: no junction piece fits, and the
    // road ends under the through road's edge as any overlaid road does (before the T rule it started at the
    // piece's port, 1.25 m past its corner, where no piece could be fitted and the whole part was a gap)
    let net = place(&side_road_that_turns_back((450.0, 455.0)));
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    assert_eq!(net.overlays.len(), 1);
    let [r] = net.junctions_refused.as_slice() else {
        panic!("{:?}", net.junctions_refused)
    };
    assert!(
        r.angles.arm_deg[0] > T_ARM_MAX_DEG,
        "{r:?}: the road runs back on itself"
    );
    // it starts under the through road's edge with its cap, not at a port
    let nearest = net
        .roads
        .iter()
        .filter(|p| {
            matches!(p.kind, PlacedKind::Piece | PlacedKind::EndCap)
                && p.slot.stretch.starts_with("2:")
        })
        .flat_map(|p| [p.start.y, p.end.y])
        .map(|y| (y - 500.0).abs())
        .fold(f64::MAX, f64::min);
    assert!(
        nearest > 0.0 && nearest <= half(Family::Asf3) + 1e-6,
        "the road starts {nearest} m from the through road's centre line"
    );
    assert!(
        net.gaps.iter().all(|g| !g.stretch.starts_with("2:")),
        "{:?}",
        net.gaps
    );
}

#[test]
fn a_part_shorter_than_the_shortest_piece_is_not_reported() {
    let net = place(&side_road_that_turns_back((497.0, 507.0)));
    assert!(
        net.gaps.iter().all(|g| !g.stretch.starts_with("2:")),
        "{:?}",
        net.gaps
    );
}

#[test]
fn a_road_that_ends_under_another_and_gets_no_piece_is_reported() {
    // 0.75 m after the exit of the junction at node 2 the road turns back by 135 degrees, so that no piece gets
    // forward on it, and it ends under a gravel road that has no junction model with it: the cut at the end finds
    // no piece
    let mut features = vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 5, 3],
            &[
                (0.0, 500.0),
                (300.0, 500.0),
                (306.25, 500.0),
                (225.0, 580.0),
            ],
        ),
        feature(2, Family::Asf3, &[2, 7], &[(300.0, 500.0), (300.0, 200.0)]),
    ];
    features.push(feature(
        3,
        Family::Grav,
        &[8, 3, 9],
        &[(100.0, 680.0), (225.0, 580.0), (400.0, 440.0)],
    ));
    let net = place(&features);
    let gaps: Vec<_> = net.gaps.iter().filter(|g| g.nothing_placed).collect();
    assert_eq!(gaps.len(), 1, "{:?} / {:?}", net.gaps, net.overlays);
}

#[test]
fn an_access_road_the_placement_has_no_road_for_is_an_unplaced_entry() {
    let net = place(&[feature(
        1,
        Family::Grav,
        &[1, 2],
        &[(100.0, 100.0), (200.0, 100.0)],
    )]);
    let entry = |stretch: &str| CutAccess {
        stretch: stretch.to_string(),
        lot: "osm/way/100".to_string(),
        cut_m: 4.0,
        entry: (200.0, 100.0),
        node: 9,
    };
    let placed = entry("1:1-2");
    let gone = entry("7:1-2");
    assert_eq!(
        entries_without_road(&net, &[placed.clone(), gone.clone()]),
        std::slice::from_ref(&gone)
    );
    assert_eq!(entries_without_road(&net, &[placed]), Vec::new());
    assert_eq!(entries_without_road(&net, &[]), Vec::new());
}

// ---- a deck pinned to a junction port: a bridge that starts right behind it ----

/// The length of the longest bridge model of Asf3: what a bridge without a fitted part gets, so that `count`
/// copies of it cover a bridge `count` times as long.
fn deck_model() -> f64 {
    longest_bridge(&catalog(), Family::Asf3).unwrap().length
}

/// A street along y = 500, a side road that leaves (500, 500) at `deg` from the +x axis: a stub 7.2 m long
/// (6.25 m to the junction's side port and 0.95 m, so that no approach fits), a bridge `count * l` m long on
/// the same heading, then 300 m of road. `from_port` lists the ways from the junction outwards, else from the
/// far end inwards (the chain then runs the other way). Returns the features, the bridge's node nearer the
/// street and its far node. For `deg` other than 90 it asserts that the side port of `kr_t_asf3_asf3`, placed
/// square at (500, 500), is 1.0 to 3.0 m from the nearer node: the case this is about.
fn pinned_deck(deg: f64, count: f64, from_port: bool) -> (Vec<Feature>, (f64, f64), (f64, f64)) {
    let at = |len: f64| {
        (
            500.0 + len * deg.to_radians().cos(),
            500.0 + len * deg.to_radians().sin(),
        )
    };
    let len = count * deck_model();
    let near = at(7.2);
    let far = at(7.2 + len);
    // A run starts where a stretch's arm has no partner, so the crossing is numbered below the deck's nearer
    // node to start the side run at the junction, above it to start the run at the road's far end.
    let cross = if from_port { 2 } else { 9 };
    let stub = feature(2, Family::Asf3, &[cross, 4], &[(500.0, 500.0), near]);
    let deck = bridge_feature(3, &[4, 5], &[near, far]);
    let after = feature(4, Family::Asf3, &[5, 6], &[far, at(7.2 + len + 300.0)]);
    let street = feature(
        1,
        Family::Asf3,
        &[1, cross, 3],
        &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
    );
    let side = if from_port {
        vec![stub, deck, after]
    } else {
        let mut ways = [stub, deck, after];
        ways.reverse();
        ways.iter_mut()
            .map(|w| {
                w.points.reverse();
                w.nodes.reverse();
                w.clone()
            })
            .collect()
    };
    if (deg - 90.0).abs() > 1e-9 {
        // the port of the square piece the fixture relies on: it has to be where the stub begins
        let square = place(&t_network(Family::Asf3));
        let j = of_kind(&square, PlacedKind::Junction)
            .first()
            .copied()
            .unwrap();
        let cat = catalog();
        let model = cat.t_junction(Family::Asf3, Family::Asf3).unwrap();
        let port = model.side_ports.first().unwrap();
        let (px, py, _) = world_port(j, port.x, port.z, port.heading);
        let d = dist((px, py), near);
        assert!(
            (1.0..=3.0).contains(&d),
            "the port is {d} m from the stub's end"
        );
    }
    let mut features = vec![street];
    features.extend(side);
    (features, near, far)
}

/// The bridge models of the network, nearest to the street at (500, 500) first, each turned so that it points
/// away from the street.
fn deck_away(net: &PlacedNetwork) -> Vec<(Pose, Pose)> {
    let mut decks: Vec<(f64, (Pose, Pose))> = of_kind(net, PlacedKind::Bridge)
        .into_iter()
        .map(|r| {
            let (near, far) = (r.start, r.end);
            let (dn, df) = (
                dist((near.x, near.y), (500.0, 500.0)),
                dist((far.x, far.y), (500.0, 500.0)),
            );
            if dn <= df {
                (dn, (near, far))
            } else {
                // the road is walked from the far end inwards: turn the deck round, headings included
                let flip = |p: Pose| Pose {
                    heading: p.heading + std::f64::consts::PI,
                    ..p
                };
                (df, (flip(far), flip(near)))
            }
        })
        .collect();
    decks.sort_by(|a, b| a.0.total_cmp(&b.0));
    decks.into_iter().map(|(_, pair)| pair).collect()
}

#[test]
fn a_deck_behind_a_port_lies_on_its_line() {
    let (features, near, far) = pinned_deck(98.0, 1.0, true);
    let net = place(&features);
    let decks = deck_away(&net);
    let [(start, end)] = decks.as_slice() else {
        panic!("{decks:?}")
    };
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 1);
    assert!(dist((start.x, start.y), near) < 1.5, "{start:?}");
    assert!(dist((end.x, end.y), far) < 1.5, "{end:?}"); // 3.5 m and more before the change
}

#[test]
fn a_deck_is_turned_by_ten_degrees_at_most() {
    let (features, _, _) = pinned_deck(105.0, 1.0, true);
    let net = place(&features);
    let (start, _) = deck_away(&net)[0];
    // the port points at 90 degrees (heading 0); the line needs more than 15
    let turned = start.heading.to_degrees().abs();
    assert!((turned - BRIDGE_PIVOT_MAX_DEG).abs() < 1e-6, "{turned}");
    assert!(
        net.kinks
            .iter()
            .any(|k| (k.heading_error_deg - 10.0).abs() < 1e-6),
        "{:?}",
        net.kinks
    );
}

#[test]
fn a_chain_of_models_turns_as_one() {
    let (features, _, far) = pinned_deck(98.0, 3.0, true);
    let net = place(&features);
    let decks = deck_away(&net);
    assert_eq!(decks.len(), 3);
    for pair in decks.windows(2) {
        assert!(dist((pair[0].1.x, pair[0].1.y), (pair[1].0.x, pair[1].0.y)) < 1e-6);
        assert!((pair[0].0.heading - pair[1].0.heading).abs() < 1e-9);
    }
    assert!(dist((decks[2].1.x, decks[2].1.y), far) < 1.5);
}

#[test]
fn a_square_deck_behind_a_port_is_not_turned() {
    let (features, _, far) = pinned_deck(90.0, 1.0, true);
    let net = place(&features);
    let (start, end) = deck_away(&net)[0];
    assert!(start.heading.abs() < 1e-6 && dist((end.x, end.y), far) < 1.0);
    assert!(net.kinks.is_empty(), "{:?}", net.kinks);
}

#[test]
fn a_deck_that_ends_at_a_port_points_at_it() {
    let (features, _, far) = pinned_deck(98.0, 1.0, false);
    let net = place(&features);
    // which way the chain runs is the fixture's business: make sure this is the other case
    let side = net
        .chains
        .iter()
        .find(|c| c.iter().any(|i| net.roads[*i].kind == PlacedKind::Bridge))
        .unwrap();
    assert!(
        dist(
            (net.roads[side[0]].start.x, net.roads[side[0]].start.y),
            (500.0, 500.0)
        ) > 100.0
    );
    let (start, end) = deck_away(&net)[0];
    assert!(dist((end.x, end.y), far) < 0.5, "{end:?}"); // the approach closes on the deck's line
    // the side port of the placed junction, in the world
    let j = of_kind(&net, PlacedKind::Junction)[0];
    let cat = catalog();
    let model = cat.t_junction(Family::Asf3, Family::Asf3).unwrap();
    let port = model.side_ports[0];
    let (px, py, _) = world_port(j, port.x, port.z, port.heading);
    // the port lies on the deck's axis: its distance from the line through `start` and `end`
    let along = dist((start.x, start.y), (end.x, end.y));
    let (ux, uy) = ((end.x - start.x) / along, (end.y - start.y) / along);
    let beside = ((px - start.x) * uy - (py - start.y) * ux).abs();
    assert!(beside < 0.05, "{beside}"); // about 1 m before the change
}

#[test]
fn both_directions_put_the_deck_in_the_same_place() {
    let a = deck_away(&place(&pinned_deck(98.0, 1.0, true).0))[0];
    let b = deck_away(&place(&pinned_deck(98.0, 1.0, false).0))[0];
    assert!(
        dist((a.0.x, a.0.y), (b.0.x, b.0.y)) < 1.5 && dist((a.1.x, a.1.y), (b.1.x, b.1.y)) < 1.5
    );
}

// ---- a road that comes back to a node it passed, where no junction piece is placed ----

/// A street that ends in a turning circle about 10 m across: it comes up from the south to (500, 500), goes
/// round the circle and comes back to that node from the north, straight on into itself. The circle's start is
/// the side arm there and leaves at about 43 degrees, so no T piece is placed; at the street's other end an
/// asphalt road joins it at 13 degrees, no piece either. The shape (rounded, moved) and the
/// way and node numbers are those of way 28885432 and the way it continues in on the Berchtesgaden example (©
/// OpenStreetMap contributors, `ODbL`), where the street lost all its pieces: the numbers decide which way the chain
/// runs, here from round the circle.
#[expect(
    clippy::unreadable_literal,
    reason = "OpenStreetMap way and node numbers, as written there"
)]
fn turning_circle() -> Vec<Feature> {
    vec![
        feature(
            28885432,
            Family::City,
            &[
                317500236,
                12587533407,
                6283509082,
                7461285817,
                6283509084,
                317500182,
                317500240,
                6283509083,
                317500239,
                7461288123,
                7461285818,
                317500237,
                317500236,
                317500235,
                317500233,
                317500232,
                7461285816,
                317500227,
            ],
            &[
                (500.0, 500.0),
                (498.2, 503.2),
                (496.1, 505.0),
                (494.9, 507.4),
                (494.9, 510.4),
                (495.8, 513.0),
                (498.9, 514.3),
                (502.1, 513.9),
                (503.9, 512.3),
                (504.9, 509.3),
                (503.9, 506.0),
                (501.9, 503.7),
                (500.0, 500.0),
                (500.9, 491.6),
                (499.9, 482.2),
                (497.0, 475.0),
                (487.1, 462.6),
                (477.7, 451.7),
            ],
        ),
        feature(
            28885464,
            Family::City,
            &[
                254043251, 4568836483, 317500527, 4568836482, 317500528, 317500529, 317500530,
                317500531, 7461285814, 317500532, 317500533, 7461285815, 2704042528, 317500227,
            ],
            &[
                (448.7, 348.7),
                (446.8, 351.0),
                (444.9, 354.4),
                (444.0, 357.3),
                (443.4, 361.2),
                (453.0, 379.7),
                (458.3, 386.0),
                (466.8, 395.2),
                (470.6, 402.3),
                (472.4, 410.3),
                (474.0, 421.5),
                (475.0, 431.8),
                (475.7, 441.5),
                (477.7, 451.7),
            ],
        ),
        feature(
            196249360,
            Family::Asf3,
            &[254043250, 317500528],
            &[(437.9, 346.5), (443.4, 361.2)],
        ),
    ]
}

#[test]
fn a_street_that_comes_back_to_its_own_node_is_placed_all_the_way() {
    let net = place(&turning_circle());
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 0);
    assert_eq!(
        net.junctions_refused.len(),
        2,
        "{:?}",
        net.junctions_refused
    );
    // the street between the circle and the asphalt road, about 160 m, has its pieces all the way: a fit that
    // ran on along the line through the circle's node lost its way and the street got none
    for along in [
        (497.0, 475.0),
        (477.7, 451.7),
        (472.4, 410.3),
        (453.0, 379.7),
    ] {
        assert!(
            net.roads.iter().any(|r| r.kind == PlacedKind::Piece
                && (dist((r.start.x, r.start.y), along) < 8.0
                    || dist((r.end.x, r.end.y), along) < 8.0)),
            "no piece near {along:?}"
        );
    }
}

#[test]
fn a_part_that_starts_under_a_road_and_ends_at_a_junction_port_keeps_the_default_start_depth() {
    // The far end of the Mud track is fixed to the port of a junction piece, so its start stays at the default
    // depth under the Asf3 road: another start shifts the lattice of pieces and the part would miss the port.
    // At 50 degrees the default depth does not hide the end, so the start search (which this guards against)
    // would pick a nearer depth (1.0 m instead of 1.75 m).
    let a = f64::to_radians(50.0);
    let len = 300.0;
    let end = (500.0 + len * a.cos(), 500.0 + len * a.sin());
    let (dx, dy) = (-a.sin(), a.cos());
    let features = vec![
        feature(
            1,
            Family::Asf3,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        feature(2, Family::Mud, &[2, 4], &[(500.0, 500.0), end]),
        // a through road across the end of the track, so that it ends at a junction piece
        feature(
            3,
            Family::Asf3,
            &[5, 4, 6],
            &[
                (end.0 - 400.0 * dx, end.1 - 400.0 * dy),
                end,
                (end.0 + 400.0 * dx, end.1 + 400.0 * dy),
            ],
        ),
    ];
    let net = place(&features);
    assert!(
        !of_kind(&net, PlacedKind::Junction).is_empty(),
        "the track must end at a junction piece"
    );
    let first = net
        .roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Piece && r.family == Family::Mud)
        .flat_map(|r| [r.start, r.end])
        .map(|p| dist((p.x, p.y), (500.0, 500.0)))
        .fold(f64::MAX, f64::min);
    let default = default_depth(half(Family::Asf3));
    assert!(
        (first - default).abs() < 0.01,
        "the first Mud piece starts {first:.3} m from the crossing, not at the default depth {default:.3} m"
    );
    assert!(net.gaps.is_empty(), "{:?}", net.gaps);
}

#[test]
fn the_shift_rounds_fit_only_what_the_shifts_touch() {
    let graph = build_graph(&offset_ladder(40.0, 6.0));
    let memo_cat = catalog();
    let placed = place_network(&graph, &memo_cat).unwrap();
    let fresh_cat = catalog();
    let baseline = place_network(&graph, &fresh_cat).unwrap();
    assert_eq!(placed, baseline);
    let (asked, made, _) = memo_cat.fits().counts();
    // Round 1 makes 7 distinct fits (the two through roads, the side road, and 2 repair_port trials) and round 2
    // asks 5 (reusing road 1's 2 fits and side road 3's repair_port fit), so `made < asked / 2` cannot hold on
    // this fixture; round 2 reuses what the shifts do not touch.
    assert!(made < asked, "asked {asked} made {made}");
    assert!(asked - made >= 3, "asked {asked} made {made}");
}

#[test]
fn a_shared_memo_never_changes_a_placement() {
    let first_features = ladder_with_an_angled_side();
    let mut moved_features = ladder_with_an_angled_side();
    let angled = moved_features.last_mut().unwrap();
    angled.points[1].0 += 1.0;

    let shared_cat = catalog();
    let _first = place_network(&build_graph(&first_features), &shared_cat).unwrap();
    let second = place_network(&build_graph(&moved_features), &shared_cat).unwrap();

    let fresh_cat = catalog();
    let third = place_network(&build_graph(&moved_features), &fresh_cat).unwrap();
    assert_eq!(second, third);

    // also the case of a side road whose top road moved (junction node 11 moved 1 m along the through road)
    let mut top_moved = ladder_with_an_angled_side();
    top_moved[0].points[2].0 += 1.0;
    let top_angled = top_moved.last_mut().unwrap();
    top_angled.points[0].0 += 1.0;
    let second_top = place_network(&build_graph(&top_moved), &shared_cat).unwrap();
    let third_top = place_network(&build_graph(&top_moved), &catalog()).unwrap();
    assert_eq!(second_top, third_top);
}

#[test]
fn the_depth_search_takes_the_same_depth_with_prefetch() {
    let bend = (900.0, 500.0 + 400.0 * 20_f64.to_radians().tan());
    let street = [(100.0, 500.0), (500.0, 500.0), bend];
    let mut features = vec![
        feature(1, Family::City, &[1, 2, 3], &street),
        feature(2, Family::Mud, &[2, 4], &[(500.0, 500.0), (500.0, 800.0)]),
    ];
    // Include a 20-degree overlay meeting that exhausts STALL_TRIES and records `ends_showing`: the track has no
    // cap here (the maps' cap would hide its end), so the depth search runs.
    let angled = meeting(Family::Mud, 10, Family::Mud, 11, 20.0, true);
    let offset = |(x, y): (f64, f64)| (x, y + 1000.0);
    for mut f in angled {
        f.way_id += 100;
        f.id = format!("osm/way/{}/0", f.way_id);
        f.nodes = f.nodes.into_iter().map(|n| n + 100).collect();
        f.points = f.points.into_iter().map(offset).collect();
        features.push(f);
    }
    let graph = build_graph(&features);

    let run = |threads: usize| {
        let cat = catalog_without_caps(&[Family::Mud]);
        let net = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| place_network(&graph, &cat).unwrap());
        (net, cat.fits().counts())
    };

    let (net_1, counts_1) = run(1);
    let (net_2, counts_2) = run(2);
    let (net_3, counts_3) = run(3);
    assert_eq!(net_1, net_2);
    assert_eq!(net_1, net_3);
    assert_ne!(net_1.ends_showing, []);
    assert_eq!(net_1.ends_showing, net_2.ends_showing);
    assert_eq!(net_1.ends_showing, net_3.ends_showing);
    assert_eq!(counts_1, counts_2);
    assert_eq!(counts_1, counts_3);
}

// ---- the end of a road at an overlay is the family's fading end cap ----

/// The distance of `p` from the polyline `line`.
fn off_the_line(p: (f64, f64), line: &[(f64, f64)]) -> f64 {
    line.windows(2)
        .filter_map(|w| match w {
            [a, b] => {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let length2 = dx * dx + dy * dy;
                let t = if length2 > 0.0 {
                    (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Some((a.0 + t * dx - p.0).hypot(a.1 + t * dy - p.1))
            }
            _ => None,
        })
        .min_by(f64::total_cmp)
        .unwrap_or(f64::INFINITY)
}

/// The end cap of `net` nearest the crossing `at`: how far its faded edge (the one nearer the crossing) and its
/// opaque edge lie from the road along `top`.
fn cap_edges(net: &PlacedNetwork, at: (f64, f64), top: &[(f64, f64)]) -> (f64, f64) {
    let mut best: Option<(f64, (f64, f64))> = None;
    for cap in net.roads.iter().filter(|r| r.kind == PlacedKind::EndCap) {
        let (s, e) = (
            dist((cap.start.x, cap.start.y), at),
            dist((cap.end.x, cap.end.y), at),
        );
        let (opaque, faded) = if s < e {
            (cap.end, cap.start)
        } else {
            (cap.start, cap.end)
        };
        let edges = (
            off_the_line((faded.x, faded.y), top),
            off_the_line((opaque.x, opaque.y), top),
        );
        if best.is_none_or(|(near, _)| s.min(e) < near) {
            best = Some((s.min(e), edges));
        }
    }
    let Some((near, edges)) = best else {
        panic!(
            "no end cap at {at:?}: {:?}",
            of_kind(net, PlacedKind::EndCap)
        );
    };
    assert!(near < 20.0, "the nearest end cap is {near} m from {at:?}");
    edges
}

/// What the official maps do where a road ends on a road that runs on, checked on the cap that ends it: the faded
/// edge lies on that road, a bit under half a half width from its centre line, and the opaque edge stays off it.
fn assert_capped(net: &PlacedNetwork, top: &[(f64, f64)], top_half: f64, at: (f64, f64)) {
    let (faded, opaque) = cap_edges(net, at, top);
    let want = 0.45 * top_half;
    assert!(
        faded > 0.0 && faded < top_half,
        "the faded edge lies {faded:.2} m from the centre line of the road it ends under, not between the near edge \
         and the centre line (half width {top_half})"
    );
    assert!(
        (faded - want).abs() < 0.35,
        "the faded edge lies {faded:.2} m from the centre line, {want:.2} m is wanted"
    );
    assert!(
        opaque >= top_half - 0.1,
        "the opaque edge lies {opaque:.2} m from the centre line, still on the road it ends under (half width \
         {top_half})"
    );
}

#[test]
fn a_road_that_ends_on_another_at_an_overlay_ends_with_its_family_cap() {
    // a dirt track onto a gravel road at right angles, which has no junction piece: the track ends with its cap,
    // both ways round (the track may start or end at the crossing)
    for nodes in [[2_i64, 4], [4, 2]] {
        let mut side = [(500.0, 500.0), (500.0, 900.0)];
        if nodes[0] == 4 {
            side.reverse();
        }
        let net = place(&[
            feature(
                1,
                Family::Grav,
                &[1, 2, 3],
                &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
            ),
            feature(2, Family::Mud, &nodes, &side),
        ]);
        assert_eq!(net.overlays.len(), 1, "{nodes:?}");
        assert_capped(&net, &ALONG_Y_500, half(Family::Grav), (500.0, 500.0));
        assert!(
            net.ends_showing.is_empty(),
            "{nodes:?}: {:?}",
            net.ends_showing
        );
        assert!(net.gaps.is_empty(), "{nodes:?}: {:?}", net.gaps);
    }
}

#[test]
fn an_oblique_end_at_an_overlay_ends_with_its_family_cap() {
    for forward in [true, false] {
        let net = place(&meeting(Family::Grav, 1, Family::Mud, 2, 50.0, forward));
        assert_eq!(net.overlays.len(), 1, "{forward}");
        assert_capped(&net, &ALONG_Y_500, half(Family::Grav), (500.0, 500.0));
    }
}

#[test]
fn an_end_at_an_overlay_gets_its_cap_where_the_through_road_bends() {
    // a gravel road that bends by 20 degrees at the crossing, a dirt track onto it at right angles to its first leg:
    // the band is measured to the road as it bends
    let a = 20_f64.to_radians();
    let top = [
        (100.0, 500.0),
        (500.0, 500.0),
        (500.0 + 400.0 * a.cos(), 500.0 + 400.0 * a.sin()),
    ];
    let net = place(&[
        feature(1, Family::Grav, &[1, 2, 3], &top),
        feature(2, Family::Mud, &[2, 4], &[(500.0, 500.0), (500.0, 900.0)]),
    ]);
    assert_eq!(net.overlays.len(), 1);
    assert_capped(&net, &top, half(Family::Grav), (500.0, 500.0));
}

#[test]
fn a_family_without_a_cap_ends_at_an_overlay_as_before() {
    // the dirt track's models without their cap: the track is cut square under the gravel road, as it was
    let mut models = synthetic_models();
    models.retain(|path, _| !path.contains("mud_6konec"));
    let cat = PieceCatalog::from_models(&models).expect("the models are complete");
    let net = place_network(
        &build_graph(&[
            feature(
                1,
                Family::Grav,
                &[1, 2, 3],
                &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
            ),
            feature(2, Family::Mud, &[2, 4], &[(500.0, 500.0), (500.0, 900.0)]),
        ]),
        &cat,
    )
    .unwrap();
    assert_eq!(net.overlays.len(), 1);
    assert!(
        of_kind(&net, PlacedKind::EndCap)
            .iter()
            .all(|c| dist(centre(c), (500.0, 500.0)) > 50.0),
        "an end cap was placed at the overlay"
    );
    // the square end is where it was: the nearest track piece ends inside the gravel road's half width
    let nearest = ends_near_line(&net, Family::Mud, true)[0];
    assert!(
        nearest > 0.0 && nearest <= half(Family::Grav),
        "the last Mud piece ends {nearest} m from the centre line"
    );
}

/// A loop that leaves a junction and ends there again, from a place in a town where one was lost: the road through
/// the junction comes from `from` and goes on to `to` (both seen from the junction).
fn lollipop(from: (f64, f64), to: (f64, f64)) -> Vec<Feature> {
    let n = (6346.0, 7306.2);
    let round = [
        n,
        (6347.9, 7332.9),
        (6348.9, 7333.9),
        (6351.8, 7336.5),
        (6354.4, 7336.4),
        (6357.5, 7336.2),
        (6361.1, 7333.1),
        (6367.4, 7325.8),
        (6366.9, 7317.3),
        (6359.7, 7313.5),
        (6352.9, 7310.0),
        (6346.9, 7306.7),
        n,
    ];
    let mut nodes = vec![2];
    nodes.extend(101..112);
    nodes.push(2);
    vec![
        feature(1, Family::Asf3, &[1, 2], &[(n.0 + from.0, n.1 + from.1), n]),
        feature(2, Family::Asf3, &nodes, &round),
        feature(3, Family::Asf3, &[2, 3], &[n, (n.0 + to.0, n.1 + to.1)]),
    ]
}

#[test]
fn a_loop_that_ends_under_its_own_start_is_laid_whole() {
    for (from, to) in [
        // the cap of the loop's end was put where the loop crosses its own start: the rest was left away
        ((-8.3, -4.7), (-0.7, -10.8)),
        // a fit onto the shortened loop went round in circles to reach it
        ((-12.0, -9.0), (3.0, -12.0)),
    ] {
        let features = lollipop(from, to);
        let net = place(&features);
        let path: f64 = features[1]
            .points
            .windows(2)
            .map(|w| dist(w[0], w[1]))
            .sum();
        let laid: f64 = net
            .roads
            .iter()
            .filter(|r| r.slot.stretch.starts_with("2:"))
            .map(|r| dist((r.start.x, r.start.y), (r.end.x, r.end.y)))
            .sum();
        assert!(
            (0.8 * path..1.3 * path).contains(&laid),
            "{from:?}: {laid:.0} m laid of {path:.0} m"
        );
    }
}
