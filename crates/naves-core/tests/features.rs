// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Road and path features made from OSM ways.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use naves_core::catalog::Family;
use naves_core::features::{
    Feature, FeatureKind, Oneway, Source, WaterKind, WaterLine, bridge_water_lines, classify,
    painted_bridges, rail_features, road_features, road_features_beside, water_lines,
};
use naves_core::heightmap::MapGeo;
use naves_core::landcover::GeoWindow;
use naves_core::lot::Paving;
use naves_core::osm::{OsmWay, OsmWays, ways_from};
use naves_core::osmdata::read_copy;
use naves_core::project::Project;
use naves_core::roadnet::build_graph;
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

/// The expected value of a table row.
#[expect(
    clippy::unnecessary_wraps,
    reason = "reads as the row's expected value"
)]
fn road(family: Family, drivable: bool) -> Option<FeatureKind> {
    Some(FeatureKind::Road {
        service: false,
        family,
        drivable,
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
    })
}

/// A road row whose way is tagged `highway=*_link`: the ramp or slip road of its class.
fn link(family: Family, drivable: bool) -> Option<FeatureKind> {
    match road(family, drivable) {
        Some(FeatureKind::Road {
            family,
            drivable,
            bridge,
            tunnel,
            roundabout,
            layer,
            use_sidepath,
            oneway,
            paving,
            held,
            plan,
            earthwork,
            ..
        }) => Some(FeatureKind::Road {
            service: false,
            family,
            drivable,
            bridge,
            tunnel,
            roundabout,
            layer,
            use_sidepath,
            oneway,
            paving,
            held,
            plan,
            earthwork,
            link: true,
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
        }),
        other => other,
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "reads as the row's expected value"
)]
fn path(width_m: f64) -> Option<FeatureKind> {
    Some(FeatureKind::Path {
        width_m,
        street: false,
        trackbed: false,
        paving: None,
    })
}

/// The street of a lot: a driveway or a parking aisle.
#[expect(
    clippy::unnecessary_wraps,
    reason = "reads as the row's expected value"
)]
fn street(width_m: f64) -> Option<FeatureKind> {
    Some(FeatureKind::Path {
        width_m,
        street: true,
        trackbed: false,
        paving: None,
    })
}

/// A road row whose `surface` tag names `paving`.
fn road_on(family: Family, drivable: bool, paving: Paving) -> Option<FeatureKind> {
    match road(family, drivable) {
        Some(FeatureKind::Road {
            family,
            drivable,
            bridge,
            tunnel,
            roundabout,
            layer,
            use_sidepath,
            oneway,
            ..
        }) => Some(FeatureKind::Road {
            service: false,
            family,
            drivable,
            bridge,
            tunnel,
            roundabout,
            layer,
            use_sidepath,
            oneway,
            paving: Some(paving),
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
        }),
        other => other,
    }
}

/// Tags and what they classify as.
type Row<'a> = (Vec<(&'a str, &'a str)>, Option<FeatureKind>);

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one row per line of the plan's table"
)]
fn classification_table() {
    use Family::{Asf1, Asf2, Asf3, City, Grav, Mud};
    use Paving::{Paved, Unpaved};
    let cases: Vec<Row<'_>> = vec![
        (vec![("highway", "motorway")], road(Asf1, true)),
        (vec![("highway", "trunk")], road(Asf1, true)),
        (vec![("highway", "primary")], road(Asf1, true)),
        // a link is a ramp of its class, not a class of its own
        (vec![("highway", "primary_link")], link(Asf1, true)),
        (vec![("highway", "motorway_link")], link(Asf1, true)),
        (vec![("highway", "trunk_link")], link(Asf1, true)),
        (vec![("highway", "secondary")], road(Asf2, true)),
        (vec![("highway", "secondary_link")], link(Asf2, true)),
        (vec![("highway", "tertiary")], road(Asf3, true)),
        (vec![("highway", "tertiary_link")], link(Asf3, true)),
        (vec![("highway", "unclassified")], road(Asf3, true)),
        (vec![("highway", "residential")], road(City, true)),
        (vec![("highway", "living_street")], road(City, true)),
        (vec![("highway", "service")], road(City, true)),
        (
            vec![("highway", "service"), ("service", "alley")],
            road(City, true),
        ),
        (
            vec![("highway", "service"), ("service", "driveway")],
            street(3.0),
        ),
        (
            vec![("highway", "service"), ("service", "parking_aisle")],
            street(3.0),
        ),
        (
            vec![("highway", "track"), ("tracktype", "grade1")],
            road(Grav, true),
        ),
        (
            vec![("highway", "track"), ("tracktype", "grade2")],
            road(Grav, true),
        ),
        (
            vec![("highway", "track"), ("surface", "asphalt")],
            road_on(Grav, true, Paved),
        ),
        (
            vec![("highway", "track"), ("surface", "compacted")],
            road_on(Grav, true, Unpaved),
        ),
        (
            vec![("highway", "track"), ("surface", "gravel")],
            road_on(Grav, true, Unpaved),
        ),
        // the tracktype wins over the surface
        (
            vec![
                ("highway", "track"),
                ("tracktype", "grade3"),
                ("surface", "asphalt"),
            ],
            road_on(Mud, true, Paved),
        ),
        (vec![("highway", "track")], road(Mud, true)),
        (
            vec![("highway", "track"), ("surface", "dirt")],
            road_on(Mud, true, Unpaved),
        ),
        (
            vec![("highway", "track"), ("tracktype", "grade3")],
            road(Mud, true),
        ),
        (
            vec![("highway", "track"), ("tracktype", "grade4")],
            road(Mud, false),
        ),
        (
            vec![("highway", "track"), ("tracktype", "grade5")],
            road(Mud, false),
        ),
        // smoothness beats the tracktype
        (
            vec![
                ("highway", "track"),
                ("tracktype", "grade1"),
                ("smoothness", "horrible"),
            ],
            road(Mud, false),
        ),
        (
            vec![("highway", "track"), ("smoothness", "very_horrible")],
            road(Mud, false),
        ),
        (
            vec![("highway", "track"), ("smoothness", "impassable")],
            road(Mud, false),
        ),
        (
            vec![("highway", "track"), ("smoothness", "bad")],
            road(Mud, true),
        ),
        (vec![("highway", "path")], path(1.6)),
        (vec![("highway", "footway")], path(1.6)),
        (vec![("highway", "cycleway")], path(1.6)),
        (vec![("highway", "bridleway")], path(1.6)),
        (vec![("highway", "steps")], path(1.6)),
        // a pedestrian line is a street, built as a residential one is
        (vec![("highway", "pedestrian")], road(Family::City, true)),
        (
            vec![("highway", "pedestrian"), ("surface", "paving_stones")],
            road_on(Family::City, true, Paved),
        ),
        (
            vec![("highway", "pedestrian"), ("surface", "gravel")],
            road_on(Family::City, true, Unpaved),
        ),
        // a hiking grade does nothing to a street (#135), and the harder ones leave no trace as anywhere
        (
            vec![("highway", "pedestrian"), ("sac_scale", "hiking")],
            road(Family::City, true),
        ),
        (
            vec![
                ("highway", "pedestrian"),
                ("sac_scale", "demanding_mountain_hiking"),
            ],
            path(1.0),
        ),
        (
            vec![("highway", "pedestrian"), ("trail_visibility", "bad")],
            None,
        ),
        // an area is no line: the lot stage makes the paved ground of it
        (
            vec![("highway", "pedestrian"), ("area", "yes")],
            None,
        ),
        (
            vec![("highway", "path"), ("sac_scale", "hiking")],
            path(1.6),
        ),
        (
            vec![("highway", "path"), ("sac_scale", "mountain_hiking")],
            path(1.6),
        ),
        (
            vec![
                ("highway", "path"),
                ("sac_scale", "demanding_mountain_hiking"),
            ],
            path(1.0),
        ),
        (
            vec![("highway", "path"), ("sac_scale", "alpine_hiking")],
            None,
        ),
        (
            vec![
                ("highway", "path"),
                ("sac_scale", "demanding_alpine_hiking"),
            ],
            None,
        ),
        (
            vec![
                ("highway", "path"),
                ("sac_scale", "difficult_alpine_hiking"),
            ],
            None,
        ),
        (vec![("highway", "path"), ("trail_visibility", "bad")], None),
        (
            vec![("highway", "path"), ("trail_visibility", "horrible")],
            None,
        ),
        (vec![("highway", "path"), ("trail_visibility", "no")], None),
        (
            vec![("highway", "path"), ("trail_visibility", "good")],
            path(1.6),
        ),
        (vec![("highway", "construction")], None),
        (vec![("highway", "proposed")], None),
        (vec![("highway", "raceway")], None),
        (vec![("highway", "platform")], None),
        (vec![("highway", "abandoned")], None),
        (vec![("highway", "razed")], None),
        (vec![("highway", "residential"), ("area", "yes")], None),
        (
            vec![("highway", "residential"), ("area", "no")],
            road(City, true),
        ),
        // not roads
        (vec![("highway", "bus_stop")], None),
        (vec![("highway", "crossing")], None),
        (vec![("highway", "via_ferrata")], None),
        (vec![("name", "x")], None),
        (vec![], None),
    ];
    for (pairs, expected) in cases {
        let mut got = classify(&tags(&pairs));
        // the table does not look at the direction (see `oneway_values_are_read`)
        let mut unclassified = false;
        // `None` where the way is no road at all (a driveway is a street): only a road carries the flag
        let mut service: Option<bool> = None;
        if let Some(FeatureKind::Road {
            oneway,
            unclassified: u,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
            service: s,
            ..
        }) = &mut got
        {
            *oneway = Oneway::No;
            // read only for the barriers of a level crossing: only `highway=unclassified` sets it
            unclassified = std::mem::take(u);
            // read only for the corridor step, which may cut a service road out of a railway's bed
            service = Some(std::mem::take(s));
        }
        assert_eq!(
            unclassified,
            pairs.contains(&("highway", "unclassified")),
            "{pairs:?}"
        );
        if let Some(service) = service {
            assert_eq!(
                service,
                pairs.contains(&("highway", "service")),
                "{pairs:?}"
            );
        }
        assert_eq!(got, expected, "{pairs:?}");
    }
}

#[test]
fn a_road_keeps_its_surface_as_paving_and_the_family_does_not_change() {
    use Family::{Asf3, City, Mud};
    let with = |highway: &str, extra: &[(&str, &str)], surface: Option<&str>| {
        let mut pairs = vec![("highway", highway)];
        pairs.extend_from_slice(extra);
        if let Some(value) = surface {
            pairs.push(("surface", value));
        }
        classify(&tags(&pairs))
    };
    // `highway=service` is a service road, which the flag says (spec 5.5): the cases below are about the paving
    let service_road = |mut kind: Option<FeatureKind>| {
        if let Some(FeatureKind::Road { service, .. }) = &mut kind {
            *service = true;
        }
        kind
    };
    assert_eq!(
        with("service", &[], Some("fine_gravel")),
        service_road(road_on(City, true, Paving::Unpaved))
    );
    assert_eq!(
        with("service", &[], Some("asphalt")),
        service_road(road_on(City, true, Paving::Paved))
    );
    assert_eq!(with("service", &[], None), service_road(road(City, true)));
    assert_eq!(
        with("service", &[], Some("foo")),
        service_road(road(City, true))
    );
    assert_eq!(
        with("tertiary", &[], Some("gravel")),
        road_on(Asf3, true, Paving::Unpaved)
    );
    // a track's family still follows its tags: an unpaved tag does not make it better or worse
    assert_eq!(
        with("track", &[("tracktype", "grade3")], Some("asphalt")),
        road_on(Mud, true, Paving::Paved)
    );
}

#[test]
fn only_driveways_and_parking_aisles_are_streets() {
    let kind = |pairs: &[(&str, &str)]| classify(&tags(pairs));
    assert_eq!(
        kind(&[("highway", "service"), ("service", "parking_aisle")]),
        street(3.0)
    );
    assert_eq!(
        kind(&[("highway", "service"), ("service", "driveway")]),
        street(3.0)
    );
    assert_eq!(kind(&[("highway", "footway")]), path(1.6));
    assert_eq!(
        kind(&[("highway", "path"), ("sac_scale", "hiking")]),
        path(1.6)
    );
}

#[test]
fn access_tags_do_not_change_drivable() {
    for extra in [
        ("motor_vehicle", "no"),
        ("access", "private"),
        ("vehicle", "no"),
        ("access", "forestry"),
    ] {
        let t = tags(&[("highway", "track"), ("tracktype", "grade3"), extra]);
        assert_eq!(classify(&t), road(Family::Mud, true), "{extra:?}");
    }
}

#[test]
fn bridges_and_tunnels_are_flagged() {
    let kind = |extra: (&str, &str)| classify(&tags(&[("highway", "tertiary"), extra]));
    let flags = |k: Option<FeatureKind>| match k {
        Some(FeatureKind::Road { bridge, tunnel, .. }) => (bridge, tunnel),
        other => panic!("{other:?}"),
    };
    assert_eq!(flags(kind(("bridge", "yes"))), (true, false));
    assert_eq!(flags(kind(("bridge", "viaduct"))), (true, false));
    assert_eq!(flags(kind(("bridge", "no"))), (false, false));
    assert_eq!(flags(kind(("tunnel", "yes"))), (false, true));
    assert_eq!(flags(kind(("tunnel", "culvert"))), (false, true));
    assert_eq!(flags(kind(("tunnel", "no"))), (false, false));
}

#[test]
fn a_hiking_grade_leaves_a_track_and_its_road_a_road() {
    // In the Alps mappers put the grade of a marked trail on the forest roads that belong to it: 76 tracks of the
    // Berchtesgaden test map carry one, 18.8 km, and 56 of them had no road at all (#135).
    let kind = |highway: &str, extra: (&str, &str)| classify(&tags(&[("highway", highway), extra]));
    assert_eq!(
        kind("track", ("sac_scale", "hiking")),
        road(Family::Mud, true)
    );
    assert_eq!(
        kind("track", ("sac_scale", "mountain_hiking")),
        road(Family::Mud, true)
    );
    // a track's other tags decide, so a gravel track stays gravel
    assert_eq!(
        classify(&tags(&[
            ("highway", "track"),
            ("tracktype", "grade2"),
            ("sac_scale", "hiking")
        ])),
        road(Family::Grav, true)
    );
    // a demanding grade is a trail of its own, and a high mountain grade leaves no trace
    assert_eq!(
        kind("track", ("sac_scale", "demanding_mountain_hiking")),
        path(1.0)
    );
    assert_eq!(kind("track", ("sac_scale", "alpine_hiking")), None);
    // a road above a track ignores the two grades too
    assert_eq!(
        kind("residential", ("sac_scale", "hiking")),
        road(Family::City, true)
    );
    assert_eq!(
        kind("tertiary", ("sac_scale", "mountain_hiking")),
        road(Family::Asf3, true)
    );
    assert_eq!(
        classify(&tags(&[
            ("highway", "service"),
            ("service", "driveway"),
            ("sac_scale", "hiking")
        ])),
        street(3.0)
    );
    // a path stays the footpath it was
    assert_eq!(kind("path", ("sac_scale", "hiking")), path(1.6));
    assert_eq!(kind("path", ("sac_scale", "mountain_hiking")), path(1.6));
}

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: RngSeed::Fixed(0x6665_6174),
        ..ProptestConfig::default()
    })]

    /// `hiking` and `mountain_hiking` say nothing about the ground that a way lies on: every way keeps what its own
    /// tags make it, a track and a road as well as a path.
    #[test]
    fn a_hiking_grade_changes_no_way(
        highway in prop::sample::select(vec![
            "motorway", "trunk", "primary", "secondary", "tertiary", "unclassified", "residential",
            "service", "track", "path", "footway", "living_street", "primary_link",
        ]),
        sac in prop::sample::select(vec!["hiking", "mountain_hiking"]),
    ) {
        let plain = classify(&tags(&[("highway", highway), ("tracktype", "grade2")]));
        let graded = classify(&tags(&[
            ("highway", highway),
            ("tracktype", "grade2"),
            ("sac_scale", sac),
        ]));
        prop_assert_eq!(graded, plain, "{} with {}", highway, sac);
    }

    /// A demanding grade of the mountains never gives a road: it is a trail of its own or, from `alpine_hiking` on,
    /// no trace at all.
    #[test]
    fn a_demanding_grade_never_gives_a_road(
        highway in prop::sample::select(vec![
            "motorway", "trunk", "primary", "secondary", "tertiary", "unclassified", "residential",
            "service", "track", "path", "footway", "living_street", "primary_link",
        ]),
        sac in prop::sample::select(vec![
            "demanding_mountain_hiking", "alpine_hiking",
            "demanding_alpine_hiking", "difficult_alpine_hiking",
        ]),
    ) {
        let kind = classify(&tags(&[("highway", highway), ("sac_scale", sac)]));
        prop_assert!(matches!(kind, None | Some(FeatureKind::Path { .. })), "{kind:?}");
    }
}

// --- the map frame -------------------------------------------------------------------------------------------------

fn project(extent_m: f64, horizontal: f64) -> Project {
    let mut p = Project::new("Roads", 47.601, 12.985, extent_m);
    p.scale.horizontal = horizontal;
    p
}

#[test]
fn to_map_inverts_to_geo() {
    let p = project(2000.0, 1.0);
    let frame = MapGeo::new(&p).unwrap();
    for (x, y) in [(0.0, 0.0), (1000.0, 1000.0), (123.4, 1876.5), (2000.0, 0.0)] {
        let (lat, lon) = frame.to_geo(x, y).unwrap();
        let (bx, by) = frame.to_map(lat, lon).unwrap();
        assert!(
            (bx - x).abs() < 1e-6 && (by - y).abs() < 1e-6,
            "{x},{y} -> {bx},{by}"
        );
    }
}

#[test]
fn to_map_uses_the_map_scale() {
    let full = MapGeo::new(&project(2000.0, 1.0)).unwrap();
    let half = MapGeo::new(&project(2000.0, 0.5)).unwrap();
    // 400 m east of the centre in the real world
    let (lat, lon) = full.to_geo(1400.0, 1000.0).unwrap();
    let (x_full, _) = full.to_map(lat, lon).unwrap();
    let (x_half, _) = half.to_map(lat, lon).unwrap();
    assert!((x_full - 1400.0).abs() < 1e-6);
    // the half scale map is 1000 m across: 400 real metres are 200 map metres from its centre (500)
    assert!((x_half - 700.0).abs() < 1e-6, "{x_half}");
}

// --- clipping and ids ---------------------------------------------------------------------------------------------

const MAP: f64 = 2000.0;
const INSET: f64 = 13.0;

fn way_on_map(id: i64, nodes: &[i64], at: &[(f64, f64)]) -> OsmWay {
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    OsmWay {
        id,
        tags: tags(&[("highway", "tertiary")]),
        nodes: nodes.to_vec(),
        points: at
            .iter()
            .map(|&(x, y)| frame.to_geo(x, y).unwrap())
            .collect(),
    }
}

fn features_of(ways: Vec<OsmWay>) -> Vec<Feature> {
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    road_features(&OsmWays { ways, skipped: 0 }, &frame, MAP)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

// --- bridges on driveways and parking aisles -----------------------------------------------------------------------

/// A service way at `y = 1000`, 40 m for each node after the first, with `extra` tags.
fn service(id: i64, nodes: &[i64], extra: &[(&str, &str)]) -> OsmWay {
    let at: Vec<(f64, f64)> = nodes
        .iter()
        .map(|&n| (500.0 + 40.0 * f64::from(i32::try_from(n).unwrap()), 1000.0))
        .collect();
    let mut way = way_on_map(id, nodes, &at);
    way.tags = tags(&[("highway", "service")]);
    way.tags.extend(tags(extra));
    way
}

const DRIVEWAY: (&str, &str) = ("service", "driveway");
const AISLE: (&str, &str) = ("service", "parking_aisle");
const BRIDGE: (&str, &str) = ("bridge", "yes");

/// The ids of the ways of `ways` that are roads, and of those the bridges.
fn roads_and_bridges(ways: Vec<OsmWay>) -> (Vec<i64>, Vec<i64>) {
    let found = features_of(ways);
    let of = |bridges_only: bool| {
        found
            .iter()
            .filter(|f| {
                matches!(f.kind, FeatureKind::Road { bridge, family: Family::City, drivable: true, .. }
                    if bridge || !bridges_only)
            })
            .map(|f| f.way_id)
            .collect()
    };
    (of(false), of(true))
}

#[test]
fn a_driveway_bridge_in_the_middle_of_a_road_is_a_road() {
    let ways = vec![
        service(1, &[1, 2], &[]),
        service(2, &[2, 3], &[DRIVEWAY, BRIDGE]),
        service(3, &[3, 4], &[]),
    ];
    assert_eq!(roads_and_bridges(ways), (vec![1, 2, 3], vec![2]));
}

#[test]
fn the_streets_that_lead_to_a_bridge_are_roads_with_it() {
    let ways = vec![
        service(1, &[1, 2], &[]),
        service(2, &[2, 3], &[AISLE]),
        service(3, &[3, 4], &[AISLE, BRIDGE]),
        service(4, &[4, 5], &[DRIVEWAY]),
        service(5, &[5, 6], &[]),
        // off the bridge's way: stays paint
        service(6, &[4, 9], &[DRIVEWAY]),
    ];
    assert_eq!(roads_and_bridges(ways), (vec![1, 2, 3, 4, 5], vec![3]));
}

#[test]
fn a_driveway_bridge_to_a_yard_stays_paint() {
    // a road on one side only
    let yard = vec![
        service(1, &[1, 2], &[]),
        service(2, &[2, 3], &[DRIVEWAY, BRIDGE]),
        service(3, &[3, 4], &[DRIVEWAY]),
    ];
    assert_eq!(roads_and_bridges(yard), (vec![1], vec![]));
    // out over the bridge and back to the same place on the road
    let round = vec![
        service(1, &[1, 2], &[]),
        service(2, &[2, 3], &[DRIVEWAY, BRIDGE]),
        service(3, &[3, 4, 2], &[DRIVEWAY]),
    ];
    assert_eq!(roads_and_bridges(round), (vec![1], vec![]));
}

/// A road along y = 1000 with a node every 60 m from `n` = 2 to 6, cut in two ways at its third node, and an aisle that leaves
/// it at the first, goes over a bridge 20 m off it and comes back at the node `back`.
fn aisle_loop(back: i64) -> Vec<OsmWay> {
    let at = |n: i64| (500.0 + 60.0 * f64::from(i32::try_from(n).unwrap()), 1000.0);
    let line = |id: i64, nodes: &[i64], points: &[(f64, f64)], extra: &[(&str, &str)]| {
        let mut way = way_on_map(id, nodes, points);
        way.tags = tags(&[("highway", "service")]);
        way.tags.extend(tags(extra));
        way
    };
    let (start, end) = (at(2), at(back));
    let over = [(start.0 + 10.0, 1020.0), (start.0 + 20.0, 1020.0)];
    vec![
        line(1, &[2, 3, 4], &[at(2), at(3), at(4)], &[]),
        line(2, &[4, 5, 6], &[at(4), at(5), at(6)], &[]),
        line(3, &[2, 20], &[start, over[0]], &[AISLE]),
        line(4, &[20, 21], &over, &[AISLE, BRIDGE]),
        line(5, &[21, back], &[over[1], end], &[AISLE]),
    ]
}

#[test]
fn an_aisle_with_a_bridge_that_comes_back_to_its_road_stays_paint() {
    // the next node of the same way, and one of the way the road goes on as
    for back in [3, 5] {
        assert_eq!(
            roads_and_bridges(aisle_loop(back)),
            (vec![1, 2], vec![]),
            "{back}"
        );
    }
}

#[test]
fn a_driveway_bridge_between_roads_that_join_far_away_is_a_road() {
    // the road goes round by a place 400 m off instead of straight on
    let mut ways = aisle_loop(5);
    let (from, to) = ((740.0, 1000.0), (800.0, 1000.0));
    ways[1] = way_on_map(2, &[4, 9, 5], &[from, (770.0, 1400.0), to]);
    ways[1].tags = tags(&[("highway", "service")]);
    assert_eq!(roads_and_bridges(ways), (vec![1, 2, 3, 4, 5], vec![4]));
}

#[test]
fn a_driveway_bridge_in_a_lot_stays_paint() {
    use naves_core::lot::{LotArea, LotKind, Placement};
    let ways = OsmWays {
        ways: vec![
            service(1, &[1, 2], &[]),
            service(2, &[2, 3], &[AISLE, BRIDGE]),
            service(3, &[3, 4], &[]),
        ],
        skipped: 0,
    };
    let lot = |from: f64, to: f64| LotArea {
        id: "osm/way/9".to_owned(),
        kind: LotKind::CarPark,
        placement: Placement::Ground,
        outer: vec![
            (from, 980.0),
            (to, 980.0),
            (to, 1020.0),
            (from, 1020.0),
            (from, 980.0),
        ],
        holes: Vec::new(),
        area_m2: 40.0 * (to - from),
        surface_tag: None,
        holes_dropped: 0,
    };
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    // the bridge goes from x = 580 to 620
    let is_road = |lot: LotArea| {
        road_features_beside(&ways, &frame, MAP, &[lot])
            .iter()
            .any(|f| f.way_id == 2 && matches!(f.kind, FeatureKind::Road { .. }))
    };
    assert!(!is_road(lot(570.0, 630.0)));
    assert!(is_road(lot(570.0, 610.0)), "it leads out of the lot");
}

#[test]
fn a_bridge_for_cars_that_is_only_painted_is_told() {
    // a grade of `demanding_mountain_hiking` and harder makes a trail of a track, not `hiking`
    let mut trail = service(
        3,
        &[2, 8],
        &[("sac_scale", "demanding_mountain_hiking"), BRIDGE],
    );
    trail.tags.insert("highway".into(), "track".into());
    // a track with the grade of a marked trail is the road its other tags make it
    let mut graded = service(7, &[2, 12], &[("sac_scale", "hiking"), BRIDGE]);
    graded.tags.insert("highway".into(), "track".into());
    let mut footbridge = service(4, &[2, 9], &[BRIDGE]);
    footbridge.tags.insert("highway".into(), "footway".into());
    let ways = vec![
        service(1, &[1, 2], &[]),
        // to a yard, and with no road beyond it
        service(2, &[2, 4], &[DRIVEWAY, BRIDGE]),
        trail,
        graded,
        footbridge,
        // a bridge that is built, and a driveway on the ground
        service(5, &[2, 10], &[BRIDGE]),
        service(6, &[2, 11], &[DRIVEWAY]),
    ];
    let told = painted_bridges(&ways, &features_of(ways.clone()));
    assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), vec![2, 3]);
    let (x, y) = told[0].1;
    assert!(near(x, 620.0) && near(y, 1000.0), "{x} {y}");
}

#[test]
fn a_driveway_without_a_bridge_stays_paint_and_so_does_a_long_way_round() {
    let plain = vec![
        service(1, &[1, 2], &[]),
        service(2, &[2, 3], &[DRIVEWAY]),
        service(3, &[3, 4], &[]),
    ];
    assert_eq!(roads_and_bridges(plain), (vec![1, 3], vec![]));
    let mut long = vec![
        service(1, &[1, 2], &[]),
        service(2, &[2, 3], &[DRIVEWAY, BRIDGE]),
    ];
    long.extend((3..8).map(|n| service(n, &[n, n + 1], &[DRIVEWAY])));
    long.push(service(8, &[8, 9], &[]));
    assert_eq!(roads_and_bridges(long), (vec![1, 8], vec![]));
}

#[test]
fn a_way_inside_the_map_is_kept_as_it_is() {
    let f = features_of(vec![way_on_map(
        7,
        &[1, 2, 3],
        &[(500.0, 500.0), (900.0, 700.0), (1200.0, 1500.0)],
    )]);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].nodes, vec![1, 2, 3]);
    assert_eq!(f[0].source, Source::Osm);
    assert_eq!(f[0].way_id, 7);
    assert!(near(f[0].points[1].0, 900.0) && near(f[0].points[1].1, 700.0));
    assert_eq!(f[0].points.len(), f[0].nodes.len());
}

#[test]
fn clipped_way_ends_at_the_inset_border() {
    // from far west of the map to far east, with a node inside
    let f = features_of(vec![way_on_map(
        9,
        &[10, 11, 12],
        &[(-500.0, 1000.0), (1000.0, 1000.0), (2500.0, 1000.0)],
    )]);
    assert_eq!(f.len(), 1);
    let feature = &f[0];
    assert_eq!(feature.nodes.len(), 3);
    assert!(
        feature.nodes[0] < 0 && feature.nodes[2] < 0,
        "{:?}",
        feature.nodes
    );
    assert_ne!(feature.nodes[0], feature.nodes[2]);
    assert_eq!(feature.nodes[1], 11, "interior nodes keep their ids");
    assert!(near(feature.points[0].0, INSET) && near(feature.points[0].1, 1000.0));
    assert!(near(feature.points[2].0, MAP - INSET));
}

#[test]
fn a_way_touching_only_outside_gives_nothing() {
    let f = features_of(vec![
        way_on_map(1, &[1, 2], &[(-900.0, -900.0), (-100.0, -50.0)]),
        // inside the map but outside the inset border
        way_on_map(2, &[3, 4], &[(2.0, 100.0), (8.0, 1900.0)]),
    ]);
    assert!(f.is_empty(), "{f:?}");
}

#[test]
fn a_way_that_leaves_and_comes_back_gives_two_features() {
    let f = features_of(vec![way_on_map(
        5,
        &[1, 2, 3, 4],
        &[
            (500.0, 500.0),
            (500.0, 2500.0),
            (1500.0, 2500.0),
            (1500.0, 500.0),
        ],
    )]);
    assert_eq!(f.len(), 2, "{f:?}");
    assert_ne!(f[0].id, f[1].id);
    assert_eq!((f[0].way_id, f[1].way_id), (5, 5));
    assert!(near(f[0].points[1].1, MAP - INSET));
    assert!(near(f[1].points[0].1, MAP - INSET));
    let ids: Vec<i64> = f.iter().flat_map(|x| x.nodes.iter().copied()).collect();
    let mut negative: Vec<i64> = ids.iter().copied().filter(|n| *n < 0).collect();
    negative.sort_unstable();
    negative.dedup();
    assert_eq!(negative.len(), 2, "each cut end has its own id: {ids:?}");
}

#[test]
fn features_come_in_way_id_order_and_are_reproducible() {
    let ways = vec![
        way_on_map(30, &[1, 2], &[(100.0, 100.0), (400.0, 400.0)]),
        way_on_map(10, &[3, 4], &[(-300.0, 900.0), (600.0, 900.0)]),
        way_on_map(20, &[5, 6], &[(1000.0, -300.0), (1000.0, 600.0)]),
    ];
    let a = features_of(ways.clone());
    let b = features_of(ways);
    assert_eq!(a, b);
    let order: Vec<i64> = a.iter().map(|f| f.way_id).collect();
    assert_eq!(order, vec![10, 20, 30]);
    // the ids of the cut ends do not repeat across features
    let mut negative: Vec<i64> = a
        .iter()
        .flat_map(|f| f.nodes.iter().copied())
        .filter(|n| *n < 0)
        .collect();
    let all = negative.len();
    negative.sort_unstable();
    negative.dedup();
    assert_eq!(negative.len(), all);
}

#[test]
fn the_identity_of_a_cut_road_does_not_depend_on_other_ways() {
    let crossing =
        |id: i64, y: f64| way_on_map(id, &[id * 10, id * 10 + 1], &[(-300.0, y), (600.0, y)]);
    let alone = features_of(vec![crossing(20, 900.0)]);
    let with_lower = features_of(vec![crossing(10, 500.0), crossing(20, 900.0)]);
    let with_higher = features_of(vec![crossing(20, 900.0), crossing(30, 1500.0)]);
    let of_way_20 = |all: &[Feature]| -> Vec<Feature> {
        all.iter().filter(|f| f.way_id == 20).cloned().collect()
    };
    assert_eq!(alone.len(), 1);
    assert_eq!(of_way_20(&with_lower), alone);
    assert_eq!(of_way_20(&with_higher), alone);
    // so are the stretch ids that the object ids are built from
    let stretch_ids = |features: &[Feature]| -> Vec<String> {
        build_graph(features)
            .stretches
            .iter()
            .filter(|s| s.id.starts_with("20:"))
            .map(|s| s.id.clone())
            .collect()
    };
    assert_eq!(stretch_ids(&alone).len(), 1);
    assert_eq!(stretch_ids(&with_lower), stretch_ids(&alone));
    // cut ends never get a real node id, and never one that another way's cut end has
    let all: Vec<i64> = with_lower
        .iter()
        .chain(&with_higher)
        .flat_map(|f| [f.nodes[0], f.nodes[f.nodes.len() - 1]])
        .filter(|n| *n < 0)
        .collect();
    let mut unique = all.clone();
    unique.sort_unstable();
    unique.dedup();
    // way 20 appears in both lists with the same cut id, so it is counted twice
    assert_eq!(unique.len(), all.len() - 1);
}

#[test]
fn a_way_whose_cut_ids_would_overflow_is_left_out() {
    let f = features_of(vec![
        way_on_map(i64::MAX / 2, &[1, 2], &[(-300.0, 900.0), (600.0, 900.0)]),
        way_on_map(-5, &[3, 4], &[(-300.0, 900.0), (600.0, 900.0)]),
        way_on_map(7, &[5, 6], &[(100.0, 100.0), (400.0, 400.0)]),
    ]);
    let ways: Vec<i64> = f.iter().map(|x| x.way_id).collect();
    assert_eq!(ways, vec![7]);
}

#[test]
fn ways_that_are_not_roads_or_paths_are_left_out() {
    let mut w = way_on_map(1, &[1, 2], &[(500.0, 500.0), (900.0, 900.0)]);
    w.tags = tags(&[("highway", "construction")]);
    assert_eq!(features_of(vec![w]).len(), 0);
}

// --- the village -------------------------------------------------------------------------------------------------

#[test]
fn the_fixture_has_the_main_road_a_bridge_and_paths() {
    let p = project(900.0, 1.0);
    let frame = MapGeo::new(&p).unwrap();
    let window: GeoWindow = frame.window(100.0).unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/osm/schoenau.osm.pbf");
    let ways = ways_from(&read_copy(&fixture).unwrap().0, window);
    let features = road_features(&ways, &frame, 900.0);

    let length = |f: &Feature| -> f64 {
        f.points
            .windows(2)
            .map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1))
            .sum()
    };
    let main: f64 = features
        .iter()
        .filter(|f| {
            matches!(
                f.kind,
                FeatureKind::Road {
                    family: Family::Asf2,
                    ..
                }
            )
        })
        .map(length)
        .sum();
    assert!(main > 300.0, "only {main:.0} m of secondary road");
    assert!(features.iter().any(|f| matches!(
        f.kind,
        FeatureKind::Road {
            family: Family::City,
            ..
        }
    )));
    assert!(
        features
            .iter()
            .any(|f| matches!(f.kind, FeatureKind::Road { bridge: true, .. }))
    );
    assert!(
        features
            .iter()
            .any(|f| matches!(f.kind, FeatureKind::Path { .. }))
    );
    for f in &features {
        assert_eq!(f.points.len(), f.nodes.len());
        for &(x, y) in &f.points {
            assert!((INSET - 1e-6..=900.0 - INSET + 1e-6).contains(&x), "x {x}");
            assert!((INSET - 1e-6..=900.0 - INSET + 1e-6).contains(&y), "y {y}");
        }
    }
}

// --- streams and rivers --------------------------------------------------------------------------------------------

fn water_fixture() -> OsmWays {
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/osm/waterways.osm.pbf");
    ways_from(
        &read_copy(&fixture).unwrap().0,
        frame.window(100.0).unwrap(),
    )
}

fn water_of(ways: Vec<OsmWay>) -> Vec<Vec<(f64, f64)>> {
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    water_lines(&OsmWays { ways, skipped: 0 }, &frame, MAP)
}

fn water_way(id: i64, nodes: &[i64], at: &[(f64, f64)], pairs: &[(&str, &str)]) -> OsmWay {
    let mut w = way_on_map(id, nodes, at);
    w.tags = tags(pairs);
    w
}

/// The water under bridges and dips: the wider set of water lines.
fn bridge_water_of(ways: Vec<OsmWay>) -> Vec<WaterLine> {
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    bridge_water_lines(&OsmWays { ways, skipped: 0 }, &frame, MAP)
}

#[test]
fn streams_rivers_and_canals_are_water_lines_and_not_roads() {
    let ways = water_fixture();
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    // road: the track (1) and the way with highway and waterway (5)
    let roads: Vec<i64> = road_features(&ways, &frame, MAP)
        .iter()
        .map(|f| f.way_id)
        .collect();
    assert_eq!(roads, vec![1, 5]);
    // water: stream 2, culvert 4 left out, 5 is a road, intermittent stream 6, river 7, canal 8, tunnel=no 10
    let lines = water_lines(&ways, &frame, MAP);
    assert_eq!(lines.len(), 5, "{lines:?}");
    let first = &lines[0];
    assert_eq!(first.len(), 3);
    // 12.980 .. 12.990 at 47.6 N, the map centre is 47.601 N 12.985 E: 375 m either side of the middle, 111 m south
    assert!(first[0].0 < first[1].0 && first[1].0 < first[2].0);
    assert!((first[1].0 - 1000.0).abs() < 5.0, "{first:?}");
    assert!((first[2].0 - first[0].0 - 750.0).abs() < 10.0, "{first:?}");
    assert!(first.iter().all(|p| (p.1 - 889.0).abs() < 20.0));
}

#[test]
fn water_lines_come_in_way_id_order_and_in_order_along_the_way() {
    let w = |id| {
        water_way(
            id,
            &[1, 2],
            &[
                (100.0, 100.0 + f64::from(i32::try_from(id).unwrap())),
                (400.0, 400.0),
            ],
            &[("waterway", "stream")],
        )
    };
    let lines = water_of(vec![w(9), w(3), w(5)]);
    let ys: Vec<f64> = lines.iter().map(|l| l[0].1).collect();
    assert!(
        near(ys[0], 103.0) && near(ys[1], 105.0) && near(ys[2], 109.0),
        "{ys:?}"
    );
    // a way that leaves the map and comes back is two lines, in order along the way
    let out = water_of(vec![water_way(
        1,
        &[1, 2, 3, 4],
        &[
            (500.0, 500.0),
            (-500.0, 500.0),
            (-500.0, 900.0),
            (600.0, 900.0),
        ],
        &[("waterway", "river")],
    )]);
    assert_eq!(out.len(), 2, "{out:?}");
    assert!(near(out[0][0].1, 500.0) && near(out[1][0].1, 900.0));
}

#[test]
fn a_water_way_off_the_map_or_without_room_gives_no_line() {
    let off = water_way(
        1,
        &[1, 2],
        &[(-900.0, 100.0), (-100.0, 100.0)],
        &[("waterway", "stream")],
    );
    assert_eq!(water_of(vec![off]).len(), 0);
    // a way of one node has no line
    let mut one = water_way(2, &[1], &[(500.0, 500.0)], &[("waterway", "stream")]);
    assert_eq!(water_of(vec![one.clone()]).len(), 0);
    one.nodes.clear();
    one.points.clear();
    assert_eq!(water_of(vec![one]).len(), 0);
    // nothing of a map smaller than the inset
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    let ok = water_way(
        3,
        &[1, 2],
        &[(5.0, 5.0), (20.0, 20.0)],
        &[("waterway", "stream")],
    );
    assert_eq!(
        water_lines(
            &OsmWays {
                ways: vec![ok],
                skipped: 0
            },
            &frame,
            20.0
        )
        .len(),
        0
    );
}

#[test]
fn a_water_way_with_a_position_that_is_not_a_number_is_left_out() {
    let mut bad = water_way(
        1,
        &[1, 2],
        &[(500.0, 500.0), (900.0, 900.0)],
        &[("waterway", "stream")],
    );
    bad.points[1].0 = f64::NAN;
    let mut far = water_way(
        2,
        &[1, 2],
        &[(500.0, 500.0), (900.0, 900.0)],
        &[("waterway", "stream")],
    );
    far.points[0].1 = f64::INFINITY;
    let good = water_way(
        3,
        &[1, 2],
        &[(500.0, 500.0), (900.0, 900.0)],
        &[("waterway", "stream")],
    );
    assert_eq!(water_of(vec![bad, far, good]).len(), 1);
}

#[test]
fn only_streams_rivers_and_canals_that_are_not_tunnels_are_water_lines() {
    let at = [(500.0, 500.0), (900.0, 900.0)];
    let count = |pairs: &[(&str, &str)]| water_of(vec![water_way(1, &[1, 2], &at, pairs)]).len();
    assert_eq!(count(&[("waterway", "stream")]), 1);
    assert_eq!(count(&[("waterway", "river"), ("tunnel", "no")]), 1);
    assert_eq!(count(&[("waterway", "canal"), ("intermittent", "yes")]), 1);
    assert_eq!(count(&[("waterway", "ditch")]), 0);
    assert_eq!(count(&[("waterway", "drain")]), 0);
    assert_eq!(count(&[("waterway", "stream"), ("tunnel", "culvert")]), 0);
    assert_eq!(count(&[("waterway", "stream"), ("tunnel", "yes")]), 0);
    assert_eq!(count(&[("waterway", "stream"), ("highway", "track")]), 0);
    assert_eq!(count(&[("highway", "track")]), 0);
}

// --- water under bridges and dips ----------------------------------------------------------------------------------

#[test]
fn bridge_water_lines_take_ditches_and_drains() {
    let at = [(500.0, 500.0), (900.0, 900.0)];
    let ways = vec![
        water_way(1, &[1, 2], &at, &[("waterway", "ditch")]),
        water_way(2, &[1, 2], &at, &[("waterway", "drain")]),
    ];
    let lines = bridge_water_of(ways.clone());
    let kinds: Vec<WaterKind> = lines.iter().map(|l| l.kind).collect();
    assert_eq!(kinds, vec![WaterKind::Ditch, WaterKind::Drain]);
    assert!(lines.iter().all(|l| l.points.len() == 2), "{lines:?}");
    // the water lines of the road planning stay as they are: a ditch and a drain are none of them
    assert_eq!(water_of(ways).len(), 0);
}

#[test]
fn a_water_line_reads_its_width() {
    let at = [(500.0, 500.0), (900.0, 900.0)];
    let width = |pairs: &[(&str, &str)]| {
        let lines = bridge_water_of(vec![water_way(1, &[1, 2], &at, pairs)]);
        assert_eq!(lines.len(), 1, "{pairs:?}");
        lines[0].width()
    };
    let read = |pairs: &[(&str, &str)], want: f64| {
        let got = width(pairs);
        assert!((got - want).abs() < 1e-9, "{pairs:?}: {got} != {want}");
    };
    read(&[("waterway", "stream"), ("width", "4.5")], 4.5);
    read(&[("waterway", "stream"), ("width", "3 m")], 3.0);
    read(&[("waterway", "stream"), ("width", "3m")], 3.0);
    // what does not read as metres is no width: the kind's own width counts
    read(&[("waterway", "river"), ("width", "wide")], 10.0);
    read(&[("waterway", "canal")], 6.0);
    read(&[("waterway", "stream")], 2.0);
    read(&[("waterway", "ditch")], 2.0);
    read(&[("waterway", "drain")], 2.0);
    // neither is a width of nothing or less than nothing
    read(&[("waterway", "river"), ("width", "0")], 10.0);
    read(&[("waterway", "river"), ("width", "-3")], 10.0);
}

#[test]
fn a_water_line_names_its_way_and_whether_it_is_intermittent() {
    let at = [(500.0, 500.0), (900.0, 900.0)];
    let lines = bridge_water_of(vec![
        water_way(
            7,
            &[1, 2],
            &at,
            &[("waterway", "stream"), ("intermittent", "yes")],
        ),
        water_way(
            8,
            &[1, 2],
            &at,
            &[("waterway", "stream"), ("intermittent", "no")],
        ),
        water_way(9, &[1, 2], &at, &[("waterway", "river")]),
    ]);
    let seen: Vec<(i64, bool)> = lines.iter().map(|l| (l.way, l.intermittent)).collect();
    assert_eq!(seen, vec![(7, true), (8, false), (9, false)]);
}

#[test]
fn a_culvert_is_no_bridge_water_line() {
    let at = [(500.0, 500.0), (900.0, 900.0)];
    let count =
        |pairs: &[(&str, &str)]| bridge_water_of(vec![water_way(1, &[1, 2], &at, pairs)]).len();
    // a culvert is not at the surface, whatever the waterway says
    assert_eq!(count(&[("waterway", "ditch"), ("tunnel", "culvert")]), 0);
    assert_eq!(count(&[("waterway", "drain"), ("tunnel", "yes")]), 0);
    assert_eq!(count(&[("waterway", "stream"), ("tunnel", "culvert")]), 0);
    assert_eq!(count(&[("waterway", "ditch"), ("tunnel", "no")]), 1);
    // a way that carries a road is that road, not a water line
    assert_eq!(count(&[("waterway", "ditch"), ("highway", "track")]), 0);
    assert_eq!(count(&[("waterway", "drain"), ("highway", "footway")]), 0);
}

#[test]
fn roundabout_and_circular_set_the_flag() {
    let flag = |extra: &[(&str, &str)]| {
        let mut t = vec![("highway", "tertiary")];
        t.extend_from_slice(extra);
        match classify(&tags(&t)) {
            Some(FeatureKind::Road { roundabout, .. }) => roundabout,
            other => panic!("{other:?}"),
        }
    };
    assert!(flag(&[("junction", "roundabout")]));
    assert!(flag(&[("junction", "circular")]));
    assert!(!flag(&[("junction", "yes")]));
    assert!(!flag(&[]));
}

#[test]
fn layer_is_read_and_clamped() {
    let layer = |v: Option<&str>| {
        let mut t = vec![("highway", "tertiary")];
        if let Some(v) = v {
            t.push(("layer", v));
        }
        match classify(&tags(&t)) {
            Some(FeatureKind::Road { layer, .. }) => layer,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(layer(None), 0);
    assert_eq!(layer(Some("1")), 1);
    assert_eq!(layer(Some("-1")), -1);
    assert_eq!(layer(Some("9")), 5);
    assert_eq!(layer(Some("-9")), -5);
    assert_eq!(layer(Some("x")), 0);
}

#[test]
fn a_road_serialized_before_these_fields_still_loads() {
    let old = r#"{"Road":{"family":"Asf3","drivable":true,"bridge":false,"tunnel":false}}"#;
    let kind: FeatureKind = serde_json::from_str(old).unwrap();
    assert!(matches!(
        kind,
        FeatureKind::Road {
            roundabout: false,
            layer: 0,
            use_sidepath: false,
            ..
        }
    ));
}

#[test]
fn foot_use_sidepath_sets_its_flag_and_nothing_else_changes() {
    let flags = |extra: &[(&str, &str)]| {
        let mut t = vec![("highway", "service")];
        t.extend_from_slice(extra);
        match classify(&tags(&t)) {
            Some(FeatureKind::Road { use_sidepath, .. }) => use_sidepath,
            other => panic!("{other:?}"),
        }
    };
    assert!(!flags(&[]));
    assert!(flags(&[("foot", "use_sidepath")]));
    assert!(!flags(&[("foot", "yes"), ("footway", "sidewalk")]));
    let rest = |extra: &[(&str, &str)]| {
        let mut t = vec![("highway", "service")];
        t.extend_from_slice(extra);
        match classify(&tags(&t)) {
            Some(FeatureKind::Road {
                family,
                drivable,
                bridge,
                tunnel,
                roundabout,
                layer,
                ..
            }) => (family, drivable, bridge, tunnel, roundabout, layer),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(rest(&[]), rest(&[("foot", "use_sidepath")]));
}

#[test]
fn keep_tag_makes_held_road() {
    let flags = |extra: &[(&str, &str)]| {
        let mut t = vec![("highway", "service")];
        t.extend_from_slice(extra);
        match classify(&tags(&t)) {
            Some(FeatureKind::Road { held, plan, .. }) => (held, plan),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(flags(&[]), (false, false));
    assert_eq!(flags(&[("naves:keep", "yes")]), (true, false));
    assert_eq!(flags(&[("naves:keep", "no")]), (false, false));
    assert_eq!(
        flags(&[("naves:keep", "yes"), ("naves:plan", "yes")]),
        (true, true)
    );
    assert_eq!(flags(&[("naves:plan", "yes")]), (false, true));
}

#[test]
fn user_way_gets_user_feature_id() {
    use naves_core::edits::USER_ID_BASE;
    let frame = MapGeo::new(&project(2000.0, 1.0)).unwrap();
    let way = |id| {
        let (lat, lon) = frame.to_geo(100.0, 100.0).unwrap();
        let (lat2, lon2) = frame.to_geo(300.0, 100.0).unwrap();
        OsmWay {
            id,
            tags: tags(&[("highway", "service")]),
            nodes: vec![1, 2],
            points: vec![(lat, lon), (lat2, lon2)],
        }
    };
    let ways = OsmWays {
        ways: vec![way(USER_ID_BASE + 3), way(7)],
        skipped: 0,
    };
    let features = road_features(&ways, &frame, 2000.0);
    let user = features
        .iter()
        .find(|f| f.way_id == USER_ID_BASE + 3)
        .unwrap();
    assert_eq!(user.id, "user/way/3/0");
    assert_eq!(user.source, Source::User);
    let osm = features.iter().find(|f| f.way_id == 7).unwrap();
    assert_eq!(osm.id, "osm/way/7/0");
    assert_eq!(osm.source, Source::Osm);
}

#[test]
fn earthwork_no_is_read() {
    let earthwork = |extra: &[(&str, &str)]| {
        let mut t = vec![("highway", "service")];
        t.extend_from_slice(extra);
        match classify(&tags(&t)) {
            Some(FeatureKind::Road { earthwork, .. }) => earthwork,
            other => panic!("{other:?}"),
        }
    };
    assert!(earthwork(&[]));
    assert!(earthwork(&[("naves:earthwork", "yes")]));
    assert!(!earthwork(&[("naves:earthwork", "no")]));
}

// ---- the oneway tag ----

fn oneway_of(pairs: &[(&str, &str)]) -> Oneway {
    let kind = classify(&tags(pairs));
    let Some(FeatureKind::Road { oneway, .. }) = kind else {
        unreachable!("not a road: {kind:?}")
    };
    oneway
}

#[test]
fn oneway_values_are_read() {
    for (value, want) in [
        ("yes", Oneway::Forward),
        ("true", Oneway::Forward),
        ("1", Oneway::Forward),
        ("-1", Oneway::Backward),
        ("reverse", Oneway::Backward),
        ("no", Oneway::No),
        ("false", Oneway::No),
        ("0", Oneway::No),
        ("reversible", Oneway::No),
        ("alternating", Oneway::No),
        ("banana", Oneway::No),
    ] {
        assert_eq!(
            oneway_of(&[("highway", "primary"), ("oneway", value)]),
            want,
            "oneway={value}"
        );
    }
}

#[test]
fn a_roundabout_and_a_motorway_are_one_way_without_the_tag() {
    assert_eq!(
        oneway_of(&[("highway", "primary"), ("junction", "roundabout")]),
        Oneway::Forward
    );
    assert_eq!(oneway_of(&[("highway", "motorway")]), Oneway::Forward);
    assert_eq!(oneway_of(&[("highway", "motorway_link")]), Oneway::Forward);
    assert_eq!(
        oneway_of(&[("highway", "motorway"), ("oneway", "no")]),
        Oneway::No
    );
    assert_eq!(oneway_of(&[("highway", "primary")]), Oneway::No);
    assert_eq!(Oneway::Forward.reversed(), Oneway::Backward);
    assert_eq!(Oneway::No.reversed(), Oneway::No);
}

// --- railways -----------------------------------------------------------------------------------------------------

#[expect(
    clippy::unnecessary_wraps,
    reason = "reads as the expected value of a table row"
)]
fn rail(
    set: Family,
    trackbed_only: bool,
    bridge: bool,
    tunnel: bool,
    service: Option<&str>,
    layer: i8,
    tracks: u8,
) -> Option<FeatureKind> {
    Some(FeatureKind::Rail {
        set,
        trackbed_only,
        bridge,
        tunnel,
        service: service.map(str::to_string),
        layer,
        tracks,
    })
}

#[test]
fn rail_tags_make_rail_features() {
    let plain = |value: &str| classify(&tags(&[("railway", value)]));
    assert_eq!(
        plain("rail"),
        rail(Family::Rail, false, false, false, None, 0, 1)
    );
    assert_eq!(
        plain("light_rail"),
        rail(Family::Rail, false, false, false, None, 0, 1)
    );
    assert_eq!(
        plain("narrow_gauge"),
        rail(Family::RailSmall, false, false, false, None, 0, 1)
    );
    assert_eq!(
        plain("abandoned"),
        rail(Family::Rail, true, false, false, None, 0, 1)
    );
    assert_eq!(
        plain("disused"),
        rail(Family::Rail, true, false, false, None, 0, 1)
    );
    assert_eq!(
        plain("razed"),
        rail(Family::Rail, true, false, false, None, 0, 1)
    );
    assert_eq!(
        classify(&tags(&[
            ("railway", "rail"),
            ("bridge", "viaduct"),
            ("layer", "1"),
            ("service", "siding"),
            ("tracks", "2"),
        ])),
        rail(Family::Rail, false, true, false, Some("siding"), 1, 2)
    );
    assert_eq!(
        classify(&tags(&[
            ("railway", "rail"),
            ("tunnel", "yes"),
            ("layer", "-1")
        ])),
        rail(Family::Rail, false, false, true, None, -1, 1)
    );
    // `no` is not a bridge
    assert_eq!(
        classify(&tags(&[
            ("railway", "rail"),
            ("bridge", "no"),
            ("tunnel", "no")
        ])),
        rail(Family::Rail, false, false, false, None, 0, 1)
    );
    // what is not a line stays none, and a highway tag wins
    assert_eq!(plain("platform"), None);
    assert_eq!(plain("switch"), None);
    assert!(matches!(
        classify(&tags(&[("railway", "rail"), ("highway", "service")])),
        Some(FeatureKind::Road { .. })
    ));
}

#[test]
fn odd_rail_tags_fall_back_to_defaults() {
    let with = |extra: &[(&str, &str)]| {
        let mut all = vec![("railway", "rail")];
        all.extend_from_slice(extra);
        classify(&tags(&all))
    };
    let normal = rail(Family::Rail, false, false, false, None, 0, 1);
    // a tourist line of 600 mm gauge is a small railway whatever the usage says
    assert_eq!(
        with(&[("usage", "tourism"), ("gauge", "600")]),
        rail(Family::RailSmall, false, false, false, None, 0, 1)
    );
    // the first number of a list counts, junk and standard gauge keep the normal set
    assert_eq!(
        with(&[("gauge", "1000;1435")]),
        rail(Family::RailSmall, false, false, false, None, 0, 1)
    );
    assert_eq!(with(&[("gauge", "1435")]), normal);
    assert_eq!(with(&[("gauge", "1668;1435")]), normal);
    assert_eq!(with(&[("gauge", "wide")]), normal);
    assert_eq!(with(&[("gauge", "")]), normal);
    assert_eq!(with(&[("gauge", "nan")]), normal);
    assert_eq!(with(&[("gauge", "-5")]), normal);
    assert_eq!(with(&[("usage", "tourism")]), normal);
    assert_eq!(
        with(&[("usage", "branch"), ("service", "spur")]),
        rail(Family::Rail, false, false, false, Some("spur"), 0, 1)
    );
    // junk tracks and layers
    assert_eq!(with(&[("tracks", "many")]), normal);
    assert_eq!(with(&[("tracks", "0")]), normal);
    assert_eq!(with(&[("tracks", "-2")]), normal);
    assert_eq!(with(&[("tracks", "999")]), normal);
    assert_eq!(
        with(&[("tracks", "3")]),
        rail(Family::Rail, false, false, false, None, 0, 3)
    );
    assert_eq!(with(&[("layer", "high")]), normal);
    assert_eq!(with(&[("layer", "300")]), normal);
    assert_eq!(
        with(&[("layer", "-2")]),
        rail(Family::Rail, false, false, false, None, -2, 1)
    );
    // an unknown service is kept as the string
    assert_eq!(
        with(&[("service", "weird")]),
        rail(Family::Rail, false, false, false, Some("weird"), 0, 1)
    );
    // `railway:signal:position=bridge` is not a line tag and changes nothing
    assert_eq!(with(&[("railway:signal:position", "bridge")]), normal);
}

fn rail_way_on_map(id: i64, value: &str, nodes: &[i64], at: &[(f64, f64)]) -> OsmWay {
    OsmWay {
        tags: tags(&[("railway", value)]),
        ..way_on_map(id, nodes, at)
    }
}

#[test]
fn an_abandoned_line_is_a_trackbed_and_a_path() {
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    let rails = vec![
        rail_way_on_map(5, "rail", &[1, 2], &[(500.0, 500.0), (900.0, 500.0)]),
        rail_way_on_map(6, "abandoned", &[3, 4], &[(500.0, 700.0), (900.0, 700.0)]),
    ];
    let found = rail_features(&rails, &frame, MAP);
    let kinds: Vec<_> = found.iter().map(|f| (f.id.as_str(), &f.kind)).collect();
    assert_eq!(found.len(), 3, "{kinds:?}");
    assert_eq!(found[0].id, "osm/way/5/0");
    assert!(matches!(
        found[0].kind,
        FeatureKind::Rail {
            trackbed_only: false,
            ..
        }
    ));
    assert_eq!(found[1].id, "osm/way/6/0");
    assert!(matches!(
        found[1].kind,
        FeatureKind::Rail {
            trackbed_only: true,
            ..
        }
    ));
    // the path lies on the same line, is marked as the trackbed of a railway and has an id of its own
    assert_eq!(found[2].id, "osm/way/6/0/trackbed");
    assert_eq!(found[2].points, found[1].points);
    assert_eq!(found[2].nodes, found[1].nodes);
    assert!(matches!(
        found[2].kind,
        FeatureKind::Path {
            width_m,
            street: false,
            trackbed: true,
            paving: None,
        } if near(width_m, 3.0)
    ));
}

#[test]
fn a_rail_leaving_the_map_is_cut_like_a_road() {
    let frame = MapGeo::new(&project(MAP, 1.0)).unwrap();
    let rails = vec![rail_way_on_map(
        7,
        "rail",
        &[1, 2],
        &[(500.0, 500.0), (2500.0, 500.0)],
    )];
    let found = rail_features(&rails, &frame, MAP);
    assert_eq!(found.len(), 1);
    assert!(found[0].nodes[1] < 0);
    assert!(near(found[0].points[1].0, MAP - INSET));
}

#[test]
fn rails_are_kept_apart_from_the_ways_of_roads() {
    use naves_core::osm::rail_ways_from;
    use naves_formats::osm::{Node, OsmData, Way};
    let node = |id: i64, lon: f64| Node {
        id,
        lat: 47.5,
        lon,
        tags: BTreeMap::new(),
    };
    let way = |id: i64, nodes: &[i64], pairs: &[(&str, &str)]| Way {
        id,
        nodes: nodes.to_vec(),
        tags: tags(pairs),
    };
    let mut data = OsmData::default();
    for (id, lon) in [(1, 12.0), (2, 12.001), (3, 12.002)] {
        data.nodes.insert(id, node(id, lon));
    }
    for w in [
        way(
            10,
            &[1, 2],
            &[
                ("railway", "rail"),
                ("gauge", "1000"),
                ("usage", "main"),
                ("name", "x"),
            ],
        ),
        way(11, &[2, 3], &[("highway", "service")]),
        way(
            12,
            &[1, 3],
            &[("railway", "abandoned"), ("highway", "track")],
        ),
        way(13, &[1, 3], &[("railway", "platform")]),
        way(14, &[1, 9], &[("railway", "rail")]),
    ] {
        data.ways.insert(w.id, w);
    }
    let window = GeoWindow {
        south: 47.0,
        north: 48.0,
        west: 11.0,
        east: 13.0,
    };
    // the rails come apart from the roads, so that nothing that reads the ways of the roads sees them
    let ways = ways_from(&data, window);
    let ids: Vec<i64> = ways.ways.iter().map(|w| w.id).collect();
    assert_eq!(ids, vec![11, 12]);
    let rails = rail_ways_from(&data, window);
    assert_eq!(rails.len(), 1);
    assert_eq!(rails[0].id, 10);
    // the tags the classification reads are kept, others are not
    assert_eq!(rails[0].tags.get("gauge").map(String::as_str), Some("1000"));
    assert_eq!(rails[0].tags.get("usage").map(String::as_str), Some("main"));
    assert!(!rails[0].tags.contains_key("name"));
    assert_eq!(rails[0].nodes, vec![1, 2]);
    // a platform way is kept apart as well, and only a platform
    let platforms = naves_core::osm::rail_platforms_from(&data, window);
    assert_eq!(platforms.iter().map(|w| w.id).collect::<Vec<_>>(), vec![13]);
    assert_eq!(platforms[0].points.len(), 2);
}
