// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows of pipes that lead the water under a road or a track (`naves_core::water::pipes`).

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test fails loudly"
)]

mod waterfix;

use std::collections::{BTreeMap, BTreeSet};

use naves_core::catalog::Pipe;
use naves_core::corridor::{Pt, WaterClass};
use naves_core::culvert::PlacedPipe;
use naves_core::water::crossings::{CrossingKind, Part, Passage, ReachSpan, Spans, WaterCrossing};
use naves_core::water::levels::{Levels, water_levels};
use naves_core::water::network::{FlowNetwork, NodeRef, Reach};
use naves_core::water::passages::{PIPE_MIN_M, PIPE_ROOM_M};
use naves_core::water::pipes::{PipeRow, SHOWN_M, pipe_rows};
use naves_core::water::stands::{Built, Stand};
use waterfix::{grid, one_reach};

const DIAMETER_M: f64 = 2.46;
const LENGTH_M: f64 = 3.04;
/// How far the lowest point of the model lies under its origin.
const ORIGIN_M: f64 = 0.23;
const COVER_M: f64 = 0.5;
/// The depth of a stream's bed under its bank top.
const DEEP_M: f64 = 0.75;

fn pipe() -> Pipe {
    Pipe {
        model: "pipe.p3d".to_string(),
        length: LENGTH_M,
        diameter: DIAMETER_M,
        axis_x: false,
        bottom: -ORIGIN_M,
    }
}

/// A stream eastwards along y = 200 on ground that falls by `fall` to the east.
fn stream(fall: f64) -> (FlowNetwork, Levels) {
    let net = one_reach(
        "w",
        WaterClass::Stream,
        1.0,
        vec![(20.0, 200.0), (380.0, 200.0)],
    );
    let (levels, _) = water_levels(&net, &grid(4.0, 400.0, |x, _| 100.0 - x * fall));
    (net, levels)
}

fn bed(levels: &Levels, along: f64) -> f64 {
    levels.bank_top("w", along).unwrap() - DEEP_M
}

/// A road of 6 m straight north over the stream `w` at `x`, and its span of 5 m to either side.
fn crossing(line: &str, x: f64) -> (Passage, ReachSpan) {
    let along = x - 20.0;
    let passage = Passage {
        crossing: WaterCrossing {
            line: line.to_string(),
            rail: false,
            reach: "w".to_string(),
            at: (x, 200.0),
            along_m: along,
            angle_deg: 90.0,
            kind: CrossingKind::Culvert,
        },
        parts: vec![Part {
            reach: "w".to_string(),
            from_m: along - 5.0,
            to_m: along + 5.0,
        }],
        line: vec![((x, 100.0), (x, 300.0))],
        half_m: 3.0,
    };
    (passage, ReachSpan::left_out(along - 5.0, along + 5.0))
}

fn road(x: f64, z: f64) -> Vec<Stand> {
    (100..=300)
        .map(|y| Stand {
            at: (x, f64::from(y)),
            height_m: z,
            half_m: 3.0,
            heading: Some((0.0, 1.0)),
        })
        .collect()
}

/// The finished ground: the bed, and for each road a fill whose sides fall 2 in 3 from its shoulder 4 m off the middle.
fn ground<'a>(levels: &'a Levels, roads: &'a [(f64, f64)]) -> impl Fn(Pt) -> f64 + 'a {
    let low = bed(levels, 180.0);
    move |p| {
        roads
            .iter()
            .map(|&(x, z)| z - ((p.0 - x).abs() - 4.0).max(0.0) * 0.667)
            .fold(
                levels
                    .bank_top("w", p.0 - 20.0)
                    .map_or(low, |top| top - DEEP_M),
                f64::max,
            )
    }
}

fn rows(net: &FlowNetwork, levels: &Levels, roads: &[(f64, f64)], spans: &Spans) -> Vec<PipeRow> {
    let passages: Vec<Passage> = roads
        .iter()
        .enumerate()
        .map(|(n, &(x, _))| crossing(&format!("r{n}"), x).0)
        .collect();
    let stands: Vec<Stand> = roads.iter().flat_map(|&(x, z)| road(x, z)).collect();
    pipe_rows(
        net,
        levels,
        &passages,
        spans,
        &pipe(),
        &Built::of(&stands),
        &ground(levels, roads),
        &|_| false,
    )
}

fn spans(of: &[f64]) -> Spans {
    BTreeMap::from([(
        "w".to_string(),
        of.iter().map(|&x| crossing("", x).1).collect(),
    )])
}

/// The two ends of the lowest line of a pipe that lies along x, from west to east, and its outer diameter.
fn ends(pipe: &PlacedPipe) -> ((f64, f64), (f64, f64), f64) {
    let scale = pipe.object.scale;
    let east = pipe.object.yaw.sin().signum();
    let (half, lean) = (LENGTH_M * scale / 2.0, pipe.pitch * east);
    let middle = pipe.height - ORIGIN_M * scale / lean.cos();
    (
        (
            pipe.object.x - half * lean.cos(),
            middle - half * lean.sin(),
        ),
        (
            pipe.object.x + half * lean.cos(),
            middle + half * lean.sin(),
        ),
        DIAMETER_M * scale,
    )
}

/// The west and the east end of the row, and whether its pipes meet end to end.
fn row_ends(row: &PipeRow) -> ((f64, f64), (f64, f64), f64) {
    let mut all: Vec<_> = row.pipes.iter().map(ends).collect();
    all.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
    for pair in all.windows(2) {
        let (gap, step) = (pair[1].0.0 - pair[0].1.0, pair[1].0.1 - pair[0].1.1);
        assert!(gap.abs() < 0.02 && step.abs() < 0.02, "{gap:.3} {step:.3}");
    }
    (all[0].0, all[all.len() - 1].1, all[0].2)
}

#[test]
fn a_row_of_pipes_goes_from_bed_to_bed_and_shows_both_mouths() {
    let (net, levels) = stream(0.0);
    let z = bed(&levels, 180.0) + PIPE_ROOM_M;
    let rows = rows(&net, &levels, &[(200.0, z)], &spans(&[200.0]));
    assert_eq!(rows.len(), 1);
    let (west, east, diameter) = row_ends(&rows[0]);
    assert!((diameter - PIPE_MIN_M).abs() < 0.02, "{diameter}");
    let fills = [(200.0, z)];
    let over = ground(&levels, &fills);
    for (x, bottom) in [west, east] {
        assert!((bottom - bed(&levels, 180.0)).abs() < 0.02, "{bottom}");
        // the ground outside the mouth lies under the middle of the pipe, and not much of it stands out
        assert!(over((x, 200.0)) < bottom + diameter / 2.0);
        let inside = x + (200.0 - x).signum() * (SHOWN_M + 1.0);
        assert!(over((inside, 200.0)) > bottom + diameter / 2.0, "{x}");
    }
    assert!(west.0 < 195.0 && east.0 > 205.0);
    let ids: BTreeSet<_> = rows[0].pipes.iter().map(|p| p.object.id.clone()).collect();
    assert_eq!(ids.len(), rows[0].pipes.len());
    assert!(ids.iter().all(|id| id.as_ref().unwrap().feature == "r0"));
}

#[test]
fn a_higher_road_gets_a_wider_pipe_up_to_the_model() {
    let (net, levels) = stream(0.0);
    let low = bed(&levels, 180.0);
    let width = |high: f64| {
        let rows = rows(&net, &levels, &[(200.0, low + high)], &spans(&[200.0]));
        row_ends(&rows[0]).2
    };
    let (two, tall) = (width(2.5), width(6.0));
    assert!(two > 1.6 && two <= 2.0 + 1e-6, "{two}");
    assert!(tall > 2.1 && tall <= DIAMETER_M + 1e-6, "{tall}");
}

#[test]
fn a_pipe_under_a_road_on_a_slope_leans_with_the_bed_and_keeps_its_cover() {
    let (net, levels) = stream(0.15);
    let z = bed(&levels, 175.0) + PIPE_ROOM_M;
    let rows = rows(&net, &levels, &[(200.0, z)], &spans(&[200.0]));
    let (west, east, diameter) = row_ends(&rows[0]);
    assert!(
        west.1 - east.1 > 0.1 * (east.0 - west.0),
        "{west:?} {east:?}"
    );
    assert!((east.1 - bed(&levels, east.0 - 20.0)).abs() < 0.05);
    let lean = ((west.1 - east.1) / (east.0 - west.0)).atan();
    for x in [197.0, 200.0, 203.0] {
        let bottom = west.1 + (east.1 - west.1) * (x - west.0) / (east.0 - west.0);
        let top = bottom + diameter / lean.cos();
        assert!(top <= z - COVER_M + 0.02, "{x}: {top:.2} under {z:.2}");
    }
}

#[test]
fn a_road_with_no_room_gets_no_pipe() {
    let (net, levels) = stream(0.0);
    let z = bed(&levels, 180.0) + 1.1;
    assert_eq!(rows(&net, &levels, &[(200.0, z)], &spans(&[200.0])), []);
}

#[test]
fn two_roads_with_open_water_between_them_get_a_row_each_and_two_over_one_span_share_it() {
    let (net, levels) = stream(0.0);
    let z = bed(&levels, 180.0) + PIPE_ROOM_M;
    let apart = [(200.0, z), (230.0, z)];
    let two = rows(&net, &levels, &apart, &spans(&[200.0, 230.0]));
    assert_eq!(two.len(), 2);
    let (first, second) = (row_ends(&two[0]), row_ends(&two[1]));
    assert!(second.0.0 - first.1.0 > 6.0, "{first:?} {second:?}");
    let close = [(200.0, z), (209.0, z)];
    let joined = BTreeMap::from([("w".to_string(), vec![ReachSpan::left_out(175.0, 194.0)])]);
    let one = rows(&net, &levels, &close, &joined);
    assert_eq!(one.len(), 1);
    let (west, east, _) = row_ends(&one[0]);
    assert!(west.0 < 196.0 && east.0 > 213.0, "{west:?} {east:?}");
}

#[test]
fn a_row_goes_on_over_a_node_and_an_arm_that_joins_under_the_road_gets_its_own() {
    // the stream `w` begins 2 m before the road, where `up` from the west and `arm` from the north meet
    let (mut net, _) = stream(0.0);
    let part = |id: &str, points: Vec<Pt>, nodes: [i64; 2], into: Option<&str>| Reach {
        id: id.to_string(),
        points,
        nodes,
        downstream: into.map(|id| NodeRef::Reach(id.to_string(), 0.0)),
        ..net.reaches[0].clone()
    };
    let reaches = vec![
        part("up", vec![(20.0, 200.0), (198.0, 200.0)], [1, 2], Some("w")),
        part(
            "arm",
            vec![(198.0, 320.0), (198.0, 200.0)],
            [3, 2],
            Some("w"),
        ),
        part("w", vec![(198.0, 200.0), (380.0, 200.0)], [2, 4], None),
    ];
    net.reaches = reaches;
    let (levels, _) = water_levels(&net, &grid(4.0, 400.0, |_, _| 100.0));
    let low = levels.bank_top("w", 0.0).unwrap() - DEEP_M;
    let z = low + PIPE_ROOM_M;
    let (mut passage, _) = crossing("r", 200.0);
    passage.crossing.along_m = 2.0;
    passage.parts[0] = Part {
        reach: "w".to_string(),
        from_m: 0.0,
        to_m: 7.0,
    };
    let spans = BTreeMap::from([
        ("w".to_string(), vec![ReachSpan::left_out(0.0, 7.0)]),
        ("up".to_string(), vec![ReachSpan::left_out(175.0, 178.0)]),
        ("arm".to_string(), vec![ReachSpan::left_out(80.0, 120.0)]),
    ]);
    let rows = pipe_rows(
        &net,
        &levels,
        &[passage],
        &spans,
        &pipe(),
        &Built::of(&road(200.0, z)),
        &|p| (z - ((p.0 - 200.0).abs() - 4.0).max(0.0) * 0.667).max(low),
        &|_| false,
    );
    assert_eq!(rows.len(), 2, "{rows:?}");
    let (west, east, _) = row_ends(&rows[0]);
    assert!(west.0 < 195.0 && east.0 > 205.0, "{west:?} {east:?}");
    let taken: BTreeSet<&str> = rows
        .iter()
        .flat_map(|row| row.taken.iter().map(|part| part.reach.as_str()))
        .collect();
    assert_eq!(taken, BTreeSet::from(["arm", "up", "w"]));
}

#[test]
fn a_row_goes_on_where_the_ground_between_two_roads_or_before_a_node_stays_closed() {
    // two spans with 8 m between them, all of it under the fills of the two roads
    let (net, levels) = stream(0.0);
    let z = bed(&levels, 180.0) + 4.0;
    let fills = [(200.0, z), (218.0, z)];
    let one = rows(&net, &levels, &fills, &spans(&[200.0, 218.0]));
    assert_eq!(one.len(), 1);
    let (west, east, _) = row_ends(&one[0]);
    assert!(west.0 < 193.0 && east.0 > 225.0, "{west:?} {east:?}");

    // the stream goes on in another reach 2 m behind the span, still in the fill
    let (mut net, _) = stream(0.0);
    let after = Reach {
        id: "after".to_string(),
        points: vec![(207.0, 200.0), (380.0, 200.0)],
        nodes: [2, 3],
        ..net.reaches[0].clone()
    };
    net.reaches[0].points = vec![(20.0, 200.0), (207.0, 200.0)];
    net.reaches[0].nodes = [1, 2];
    net.reaches[0].downstream = Some(NodeRef::Reach("after".to_string(), 0.0));
    net.reaches.push(after);
    let (levels, _) = water_levels(&net, &grid(4.0, 400.0, |_, _| 100.0));
    let on = rows(&net, &levels, &[(200.0, z)], &spans(&[200.0]));
    assert_eq!(on.len(), 1);
    let (_, east, _) = row_ends(&on[0]);
    assert!(east.0 > 208.0, "{east:?}");
}

#[test]
fn a_row_ends_before_a_lower_road_beside_the_crossing_that_leaves_no_room() {
    // the fill of the road stays closed up to a path 11 m behind it, which lies a metre over the bed
    let (net, levels) = stream(0.0);
    let low = bed(&levels, 180.0);
    let roads = [(200.0, low + 6.0)];
    let mut stands = road(200.0, low + 6.0);
    stands.extend(road(213.0, low + 1.0));
    let rows = pipe_rows(
        &net,
        &levels,
        &[crossing("r0", 200.0).0],
        &spans(&[200.0]),
        &pipe(),
        &Built::of(&stands),
        &ground(&levels, &roads),
        &|_| false,
    );
    assert_eq!(rows.len(), 1);
    let (west, east, _) = row_ends(&rows[0]);
    assert!(west.0 < 191.0, "{west:?}");
    assert!(east.0 > 205.0 && east.0 < 210.0, "{east:?}");
}

#[test]
fn water_that_is_open_under_the_road_and_a_model_without_a_size_get_nothing() {
    let (net, levels) = stream(0.0);
    let z = bed(&levels, 180.0) + PIPE_ROOM_M;
    let (passage, span) = crossing("r", 200.0);
    let spans = BTreeMap::from([("w".to_string(), vec![span])]);
    let of = |pipe: &Pipe, seen: bool| {
        pipe_rows(
            &net,
            &levels,
            std::slice::from_ref(&passage),
            &spans,
            pipe,
            &Built::of(&road(200.0, z)),
            &|_| z,
            &|_| seen,
        )
        .len()
    };
    assert_eq!(of(&pipe(), false), 1);
    assert_eq!(of(&pipe(), true), 0);
    let none = Pipe {
        length: 0.0,
        ..pipe()
    };
    assert_eq!(of(&none, false), 0);
}
