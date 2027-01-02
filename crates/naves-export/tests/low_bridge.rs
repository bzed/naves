// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A bridge that stands less than `LEVEL_MAX_M` above a road it crosses is level road there: the two roads meet in
//! an ordinary junction and the bridge is built as plain road. Water under the bridge keeps it a bridge.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helper code; failing loudly is the point"
)]

mod kept;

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
            service: false,
            family,
            drivable: true,
            bridge,
            tunnel: false,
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
        Stages::NO_PLANTS,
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
        Stages::NO_PLANTS,
        &|_| false,
        &[],
        &[],
        water,
    )
}

/// A stream 2 m wide running north to south through the crossing at x = 500.
fn stream() -> WaterLine {
    WaterLine {
        way: 0,
        points: vec![(500.0, 405.0), (500.0, 435.0)],
        kind: WaterKind::Stream,
        width_m: None,
        intermittent: false,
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
        Stages::NO_PLANTS,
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

/// The whole build over a low bridge: the pipes of the culvert stand at the stream, scaled to fit.
#[cfg(unix)]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::type_complexity,
    clippy::indexing_slicing,
    reason = "test helper code; the protobuf helpers are one-off"
)]
mod culvert_build {
    use std::io::Cursor;
    use std::path::Path;

    use naves_core::bridgekind::BridgeKind;
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::objects::piece_transform;
    use naves_core::project::Project;
    use naves_export::build::build_with;
    use naves_export::generate::{Generated, Stages, generate_with};
    use naves_export::testing::FakeEnv;
    use tiff::encoder::{TiffEncoder, colortype};
    use tiff::tags::Tag;

    fn varint(mut v: u64, out: &mut Vec<u8>) {
        while v >= 0x80 {
            out.push((v & 0x7f) as u8 | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }

    fn zigzag(v: i64) -> u64 {
        ((v << 1) ^ (v >> 63)) as u64
    }

    fn bytes_field(field: u64, data: &[u8], out: &mut Vec<u8>) {
        varint(field << 3 | 2, out);
        varint(data.len() as u64, out);
        out.extend_from_slice(data);
    }

    fn varint_field(field: u64, v: u64, out: &mut Vec<u8>) {
        varint(field << 3, out);
        varint(v, out);
    }

    fn packed(values: impl IntoIterator<Item = u64>) -> Vec<u8> {
        let mut out = Vec::new();
        for v in values {
            varint(v, &mut out);
        }
        out
    }

    fn block(kind: &str, body: &[u8], file: &mut Vec<u8>) {
        let mut blob = Vec::new();
        bytes_field(1, body, &mut blob);
        let mut header = Vec::new();
        bytes_field(1, kind.as_bytes(), &mut header);
        varint_field(3, blob.len() as u64, &mut header);
        file.extend_from_slice(&u32::try_from(header.len()).unwrap().to_be_bytes());
        file.extend_from_slice(&header);
        file.extend_from_slice(&blob);
    }

    /// A minimal OSM PBF: nodes (id, lat, lon in degrees) and ways (id, node ids, tags).
    fn pbf(nodes: &[(i64, f64, f64)], ways: &[(i64, Vec<i64>, Vec<(&str, &str)>)]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut header = Vec::new();
        bytes_field(4, b"OsmSchema-V0.6", &mut header);
        block("OSMHeader", &header, &mut file);
        let mut strings: Vec<String> = vec![String::new()];
        let table = |s: &str, strings: &mut Vec<String>| -> u64 {
            if let Some(i) = strings.iter().position(|x| x == s) {
                i as u64
            } else {
                strings.push(s.to_string());
                (strings.len() - 1) as u64
            }
        };
        let mut group = Vec::new();
        for &(id, lat, lon) in nodes {
            let mut node = Vec::new();
            varint_field(1, zigzag(id), &mut node);
            varint_field(8, zigzag((lat * 1e7).round() as i64), &mut node);
            varint_field(9, zigzag((lon * 1e7).round() as i64), &mut node);
            bytes_field(1, &node, &mut group);
        }
        for (id, refs, tags) in ways {
            let mut way = Vec::new();
            varint_field(1, *id as u64, &mut way);
            let keys: Vec<u64> = tags.iter().map(|(k, _)| table(k, &mut strings)).collect();
            let vals: Vec<u64> = tags.iter().map(|(_, v)| table(v, &mut strings)).collect();
            bytes_field(2, &packed(keys), &mut way);
            bytes_field(3, &packed(vals), &mut way);
            let mut last = 0;
            let deltas: Vec<u64> = refs
                .iter()
                .map(|&r| {
                    let d = zigzag(r - last);
                    last = r;
                    d
                })
                .collect();
            bytes_field(8, &packed(deltas), &mut way);
            bytes_field(3, &way, &mut group);
        }
        let mut table_msg = Vec::new();
        for s in &strings {
            bytes_field(1, s.as_bytes(), &mut table_msg);
        }
        let mut primitive = Vec::new();
        bytes_field(1, &table_msg, &mut primitive);
        bytes_field(2, &group, &mut primitive);
        block("OSMData", &primitive, &mut file);
        file
    }

    const CENTRE: (f64, f64) = (47.55, 12.975);
    const MAP_M: f64 = 1000.0;
    const FLAT_M: f64 = 500.0;
    /// The gully is 30 m wide and `depth` deep where the stream crosses the road, and shallower along the stream by
    /// `GRADE` per metre.
    const GRADE: f64 = 0.15;

    fn lon_of(x: f64) -> f64 {
        CENTRE.1 + (x - MAP_M / 2.0) / 75_100.0
    }

    fn lat_of(y: f64) -> f64 {
        CENTRE.0 - (y - MAP_M / 2.0) / 111_000.0
    }

    /// The DEM: flat ground with a V-shaped gully north to south at x = 500, [`GRADE`] shallower per metre away from
    /// y = 500 (no gully at all for a depth of 0).
    fn dem(depth0: f64) -> Vec<u8> {
        let (west, north, pixel) = (12.96, 47.56, 0.00005);
        let (columns, rows) = (600_u32, 400_u32);
        let mut data = Vec::new();
        for row in 0..rows {
            let lat = north - (f64::from(row) + 0.5) * pixel;
            let y = (lat - CENTRE.0) * 111_000.0 + MAP_M / 2.0;
            let depth = (depth0 - GRADE * (y - 500.0).abs()).max(0.0);
            for column in 0..columns {
                let lon = west + (f64::from(column) + 0.5) * pixel;
                let x = (lon - CENTRE.1) * 75_100.0 + MAP_M / 2.0;
                let across = ((x - 500.0).abs() / 15.0).min(1.0);
                data.push((FLAT_M - depth * (1.0 - across)) as f32);
            }
        }
        let mut cur = Cursor::new(Vec::new());
        {
            let mut enc = TiffEncoder::new(&mut cur).unwrap();
            let mut img = enc
                .new_image::<colortype::Gray32Float>(columns, rows)
                .unwrap();
            let keys: [u16; 16] = [1, 1, 0, 3, 1024, 0, 1, 2, 1025, 0, 1, 1, 2048, 0, 1, 4326];
            img.encoder()
                .write_tag(Tag::ModelPixelScaleTag, &[pixel, pixel, 0.0][..])
                .unwrap();
            img.encoder()
                .write_tag(
                    Tag::ModelTiepointTag,
                    &[0.0, 0.0, 0.0, west, north, 0.0][..],
                )
                .unwrap();
            img.encoder()
                .write_tag(Tag::GeoKeyDirectoryTag, &keys[..])
                .unwrap();
            img.write_data(&data).unwrap();
        }
        cur.into_inner()
    }

    /// A gravel track east to west at y = 500 whose middle (30 m, or what a test asks for) is a bridge over the gully, with a stream in the
    /// gully's bottom.
    fn built(dir: &Path, depth: f64) -> Generated {
        built_with(dir, depth, Stages::NO_PLANTS)
    }

    fn built_with(dir: &Path, depth: f64, stages: Stages) -> Generated {
        built_over(dir, depth, 30.0, stages, "stream", &|_| {})
    }

    fn built_over(
        dir: &Path,
        depth: f64,
        deck_m: f64,
        stages: Stages,
        class: &str,
        progress: &dyn Fn(&str),
    ) -> Generated {
        let env = FakeEnv::new(&dir.join("fake")).unwrap();
        let proj = dir.join("proj");
        std::fs::create_dir_all(proj.join("dem")).unwrap();
        std::fs::create_dir_all(proj.join("osm")).unwrap();
        std::fs::write(proj.join("dem/gully.tif"), dem(depth)).unwrap();
        let nodes = [
            (50, lat_of(500.0), lon_of(100.0)),
            (51, lat_of(500.0), lon_of(500.0 - deck_m / 2.0)),
            (52, lat_of(500.0), lon_of(500.0 + deck_m / 2.0)),
            (53, lat_of(500.0), lon_of(900.0)),
            (60, lat_of(400.0), lon_of(500.0)),
            (61, lat_of(600.0), lon_of(500.0)),
        ];
        let track = vec![("highway", "track"), ("tracktype", "grade2")];
        let mut deck = track.clone();
        deck.push(("bridge", "yes"));
        let ways = [
            (10, vec![50, 51], track.clone()),
            (11, vec![51, 52], deck),
            (12, vec![52, 53], track),
            (13, vec![60, 61], vec![("waterway", class)]),
        ];
        std::fs::write(proj.join("osm/bridge.osm.pbf"), pbf(&nodes, &ways)).unwrap();
        let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
        p.scale.horizontal = 1.0;
        p.scale.height = 1.0;
        p.grid.terrain_size = 512;
        p.grid.land_size = 64;
        p.sources.dem = vec!["dem/gully.tif".into()];
        p.sources.osm = vec!["osm/bridge.osm.pbf".into()];
        p.save(&proj).unwrap();
        naves_export::osm_import::import(&proj, &p, false).unwrap();
        generate_with(&proj, &p, &env.tools(), stages, progress).unwrap()
    }

    /// The culvert of `generated` and its pipes' objects, checked: `count` pipes end to end along the stream, at its
    /// crossing, the scale and the bottom of the crossing, the pipes' top the cover under the road over them.
    fn checked_pipes(generated: &Generated) -> (f64, f64) {
        let fit = generated
            .bridges
            .iter()
            .find(|f| matches!(f.kind, BridgeKind::Culvert { .. }))
            .unwrap_or_else(|| panic!("no culvert: {:?}", generated.bridges));
        let BridgeKind::Culvert { crossings, pipe } = &fit.kind else {
            unreachable!()
        };
        assert_eq!(crossings.len(), 1, "{crossings:?}");
        let crossing = &crossings[0];
        assert_eq!(pipe, synthetic_catalog().pipe().unwrap());

        let pipes: Vec<usize> = generated
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.model == pipe.model)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(pipes.len(), crossing.count, "{:?}", generated.objects);
        let (hx, hy) = crossing.heading;
        for (n, &i) in pipes.iter().enumerate() {
            let object = &generated.objects[i];
            assert!(
                (object.scale - crossing.scale).abs() < 1e-9,
                "pipe {n}: scale {}, the crossing's {}",
                object.scale,
                crossing.scale
            );
            let length = pipe.length * crossing.scale;
            let middle = (n as f64 - (crossing.count as f64 - 1.0) / 2.0) * length;
            let (ex, ey) = (crossing.at.0 + middle * hx, crossing.at.1 + middle * hy);
            assert!(
                (object.x - ex).abs() < 1e-3 && (object.y - ey).abs() < 1e-3,
                "pipe {n} is at ({}, {}), not at ({ex}, {ey})",
                object.x,
                object.y
            );
            let bottom = f64::from(generated.heights[i]) + pipe.bottom * crossing.scale;
            assert!(
                (bottom - crossing.bottom).abs() < 0.1,
                "pipe {n}: bottom {bottom}, wanted {}",
                crossing.bottom
            );
            // the model's long axis (z here) lies along the stream: the transform's image of z
            let t = piece_transform(object, generated.heights[i]);
            let axis = if pipe.axis_x {
                (f64::from(t[0]), f64::from(t[2]))
            } else {
                (f64::from(t[6]), f64::from(t[8]))
            };
            // east, north: the image of x is (cos, -sin), of z (sin, cos)
            let (east, north) = if pipe.axis_x { (axis.0, -axis.1) } else { axis };
            // the transform carries the scale
            let norm = east.hypot(north);
            assert!(
                (east * hx + north * hy).abs() / norm > 0.999,
                "pipe {n} lies across the stream: ({east}, {north}) against ({hx}, {hy})"
            );
        }

        // the road over the pipes is at least the cover above their top
        let road = f64::from(
            generated
                .heightmap
                .sample(crossing.at.0, crossing.at.1)
                .height,
        );
        let top = crossing.bottom + pipe.diameter * crossing.scale;
        assert!(
            road >= top + naves_core::bridgekind::COVER_M - 0.05,
            "the road is at {road}, the pipes' top at {top}"
        );
        (crossing.scale, crossing.height)
    }

    #[test]
    fn the_pipes_and_pieces_keep_their_positions_in_the_world() {
        let dir = tempfile::tempdir().unwrap();
        let generated = built(dir.path(), 5.0);
        let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
        let proj = dir.path().join("proj");
        build_with(&proj, &env.tools(), Stages::NO_PLANTS, &|_| {}).unwrap();
        let seen = super::kept::assert_kept(&proj, &generated, |_| true);
        let pipe = &synthetic_catalog().pipe().unwrap().model.clone();
        assert!(seen.contains(pipe), "{seen:?}");
        assert!(seen.iter().any(|m| m.contains("\\parts\\")), "{seen:?}");
    }

    #[test]
    fn a_bridge_the_build_fills_over_a_river_is_a_culvert_with_a_level_road() {
        // a deck of at most 3 m over a river is built as a fill: the bed stops at it, and no bridge is added beside the fill
        let dir = tempfile::tempdir().unwrap();
        let water = Stages {
            water: true,
            ..Stages::NO_PLANTS
        };
        let lines = std::sync::Mutex::new(Vec::new());
        let generated = built_over(dir.path(), 0.0, 2.8, water, "river", &|step| {
            lines.lock().unwrap().push(step.to_string());
        });
        let lines = lines.into_inner().unwrap();
        let crossings = lines
            .iter()
            .find(|l| l.starts_with("Water crossings"))
            .unwrap();
        assert!(
            crossings.contains("road 0 bridge, 0 added bridge, 1 culvert, 0 ford"),
            "{crossings}"
        );
        for x in [490.0, 500.0, 510.0] {
            let road = f64::from(generated.heightmap.sample(x, 500.0).height);
            assert!(
                (road - FLAT_M).abs() < 0.5,
                "the road is at {road:.2} m at {x}"
            );
        }
        let wet: Vec<_> = generated
            .violations
            .iter()
            .filter(|v| v.rule == naves_core::validate::Rule::RoadInWater)
            .collect();
        assert!(wet.is_empty(), "{wet:?}");
    }

    #[test]
    fn with_the_water_on_the_pipes_follow_the_bed() {
        // the same bridge over a small stream: a row of pipes from bed to bed instead of the two the bridge was fitted with
        let dir = tempfile::tempdir().unwrap();
        let water = Stages {
            water: true,
            ..Stages::NO_PLANTS
        };
        let on = built_with(dir.path(), 5.0, water);
        let model = synthetic_catalog().pipe().unwrap().model.clone();
        let pipes: Vec<_> = on.objects.iter().filter(|o| o.model == model).collect();
        assert!(pipes.len() >= 3, "{pipes:?}");
        for pipe in &pipes {
            let id = pipe.id.as_ref().unwrap();
            assert!(
                id.preset == "culvert" && id.feature.starts_with("11:"),
                "{id}"
            );
        }
        let told: Vec<_> = on
            .violations
            .iter()
            .filter(|v| v.rule == naves_core::validate::Rule::BridgeCulverted)
            .collect();
        assert_eq!(told.len(), 1);
        let count = format!("built as a fill with {} culvert pipes", pipes.len());
        assert!(told[0].message.contains(&count), "{told:?}");
    }

    #[test]
    fn the_pipes_stand_at_the_stream() {
        let dir = tempfile::tempdir().unwrap();
        let generated = built(dir.path(), 5.0);
        let (scale, height) = checked_pipes(&generated);
        // a 5 m fill has room for the whole pipe, on the stream's bed
        assert!((scale - 1.0).abs() < 1e-9, "scale {scale}");
        assert!(height > 3.0, "height {height}");
    }

    #[test]
    fn a_low_bridge_gets_sunk_scaled_pipes_that_show() {
        let dir = tempfile::tempdir().unwrap();
        let generated = built(dir.path(), 1.5);
        let (scale, height) = checked_pipes(&generated);
        // the stream lies lower than the ground at the ends: the pipe is still 0.3 m above the ground at least
        assert!(height > 0.5 && height < 1.6, "height {height}");
        // as wide as the stream (2 m) and not as wide as the model
        let pipe = synthetic_catalog().pipe().unwrap().clone();
        assert!(scale < 1.0, "scale {scale}");
        assert!(
            (scale * pipe.diameter - 2.0).abs() < 0.3,
            "diameter {}",
            scale * pipe.diameter
        );
    }

    #[test]
    fn a_bridge_level_with_the_ground_is_a_fill_without_pipes() {
        let dir = tempfile::tempdir().unwrap();
        let generated = built(dir.path(), 0.0);
        let fit = generated
            .bridges
            .iter()
            .find(|f| matches!(f.kind, BridgeKind::Culvert { .. }))
            .unwrap_or_else(|| panic!("no culvert: {:?}", generated.bridges));
        let BridgeKind::Culvert { crossings, pipe } = &fit.kind else {
            unreachable!()
        };
        assert!(crossings.is_empty(), "{crossings:?}");
        assert!(
            generated.objects.iter().all(|o| o.model != pipe.model),
            "{:?}",
            generated.objects
        );
    }
}
