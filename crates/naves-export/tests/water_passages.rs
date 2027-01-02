// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The streams keep flowing where roads and railways cross them, in whole builds (design 2027-01-02, water at roads).

#![cfg(unix)]
#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test fails loudly"
)]

mod common;

use common::{project_on, quiet, setup};
use naves_core::project::HeightSolve;
use naves_core::validate::{Rule, Violation};
use naves_core::water::passages::PIPE_ROOM_M;
use naves_export::generate::{Generated, Stages, WaterBuilt, generate_with};

/// A way of the fixtures: its id, nodes and tags.
type Way = (i64, Vec<i64>, Vec<(&'static str, &'static str)>);

/// How much less than the room of a pipe the two height solves may leave, in metres.
const TOL_M: f64 = 0.1;

fn built(
    ground: impl Fn(f64, f64) -> f64,
    nodes: &[(i64, f64, f64)],
    ways: &[Way],
    solve: HeightSolve,
) -> Generated {
    let (_dir, env, proj) = setup();
    let mut p = project_on(&proj, ground, nodes, ways);
    p.roads.height_solve = solve;
    let stages = Stages {
        water: true,
        rail: true,
        keep_surroundings: true,
        ..Stages::NO_PLANTS
    };
    generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap()
}

/// A stream from north to south at x = 500, way 10.
const STREAM: [(i64, f64, f64); 2] = [(1, 500.0, 800.0), (2, 500.0, 200.0)];

fn stream() -> Way {
    (10, vec![1, 2], vec![("waterway", "stream")])
}

/// A road or a railway from west to east at y = 500, way 20.
const ACROSS: [(i64, f64, f64); 2] = [(3, 200.0, 500.0), (4, 800.0, 500.0)];

fn across(key: &'static str, value: &'static str) -> Way {
    (20, vec![3, 4], vec![(key, value)])
}

fn water(built: &Generated) -> &WaterBuilt {
    built.water_built.as_ref().unwrap()
}

/// The height of the road or the track next to `p`.
fn line_height(built: &Generated, p: (f64, f64)) -> f64 {
    naves_core::water::stands::stands_of_strips(&water(built).strips)
        .into_iter()
        .min_by(|a, b| {
            let off = |s: &naves_core::water::stands::Stand| (s.at.0 - p.0).hypot(s.at.1 - p.1);
            off(a).total_cmp(&off(b))
        })
        .unwrap()
        .height_m
}

/// The height of the bed of the water under the `n`-th crossing, `up` metres up the water from it.
fn bed(built: &Generated, n: usize, up: f64) -> f64 {
    let water = water(built);
    let crossing = &water.crossings[n];
    let reach = water
        .network
        .reaches
        .iter()
        .find(|r| r.id == crossing.reach)
        .unwrap();
    water
        .levels
        .bank_top(&reach.id, crossing.along_m - up)
        .unwrap()
        - reach.channel.depth_m
}

/// The room between the line and the bed at the `n`-th crossing.
fn room(built: &Generated, n: usize) -> f64 {
    line_height(built, water(built).crossings[n].at) - bed(built, n, 0.0)
}

fn told(built: &Generated) -> Vec<&Violation> {
    built
        .violations
        .iter()
        .filter(|v| v.rule == Rule::WaterCrossingClosed)
        .collect()
}

const SOLVES: [HeightSolve; 2] = [HeightSolve::Joints, HeightSolve::Grid];

#[test]
fn a_flat_road_or_track_over_a_stream_leaves_room_for_a_pipe() {
    for solve in SOLVES {
        for line in [
            across("highway", "tertiary"),
            across("highway", "track"),
            across("railway", "rail"),
        ] {
            let what = format!("{line:?} {solve:?}");
            let nodes = [STREAM, ACROSS].concat();
            let on = built(|_, _| 0.0, &nodes, &[stream(), line], solve);
            assert_eq!(water(&on).crossings.len(), 1, "{what}");
            let room = room(&on, 0);
            assert!(room > PIPE_ROOM_M - TOL_M, "{what}: {room:.2} m");
            assert!(told(&on).is_empty(), "{what}: {:?}", told(&on));
        }
    }
}

#[test]
fn a_stream_comes_down_a_slope_to_a_road_in_a_cut() {
    // the stream runs along the back of a ridge that is steeper than the road may climb
    let ridge = |x: f64, y: f64| (7.0 - (x - 500.0).abs() * 0.28).max(0.0) + (y - 500.0) * 0.005;
    let nodes = [STREAM, ACROSS].concat();
    let ways = [stream(), across("highway", "secondary")];
    let on = built(ridge, &nodes, &ways, HeightSolve::Joints);
    let crossing = &water(&on).crossings[0];
    let before = on.dem.sample(crossing.at.0, crossing.at.1).height;
    let road = line_height(&on, crossing.at);
    assert!(f64::from(before) - road > 1.0, "the road is in no cut");
    assert!(room(&on, 0) > PIPE_ROOM_M - TOL_M, "{:.2}", room(&on, 0));
    // from the edge of the road up, two metres at a time, no more than 20 degrees and the water's own fall
    let steepest = (3..40)
        .map(|k| f64::from(k) * 2.0)
        .map(|up| (bed(&on, 0, up + 2.0) - bed(&on, 0, up)) / 2.0)
        .fold(0.0, f64::max);
    assert!(
        steepest.atan().to_degrees() < 22.0 && steepest > 0.2,
        "{:.1} degrees",
        steepest.atan().to_degrees()
    );
}

/// A lake of 80 by 80 m the stream ends in, whose shore is 24 m south of the road.
fn to_a_lake(line: Way) -> (Vec<(i64, f64, f64)>, Vec<Way>) {
    let nodes = vec![
        (1, 500.0, 800.0),
        (2, 500.0, 476.0),
        ACROSS[0],
        ACROSS[1],
        (5, 540.0, 476.0),
        (6, 540.0, 396.0),
        (7, 460.0, 396.0),
        (8, 460.0, 476.0),
    ];
    let lake = (30, vec![2, 5, 6, 7, 8, 2], vec![("natural", "water")]);
    (nodes, vec![stream(), line, lake])
}

#[test]
fn where_the_water_cannot_come_down_the_road_rises() {
    let (nodes, ways) = to_a_lake(across("highway", "tertiary"));
    for solve in SOLVES {
        let on = built(|_, _| 0.0, &nodes, &ways, solve);
        let at = water(&on).crossings[0].at;
        let raised = line_height(&on, at) - f64::from(on.dem.sample(at.0, at.1).height);
        assert!(raised > 0.4, "{solve:?}: raised {raised:.2} m");
        assert!(
            room(&on, 0) > PIPE_ROOM_M - 2.0 * TOL_M,
            "{solve:?}: {:.2}",
            room(&on, 0)
        );
        assert!(
            on.violations.iter().all(|v| v.rule != Rule::RoadGrade),
            "{solve:?}"
        );
    }
}

#[test]
fn a_crossing_nothing_can_open_is_told_with_the_height_that_is_missing() {
    // a railway keeps its height and the lake keeps the water
    let (nodes, ways) = to_a_lake(across("railway", "rail"));
    let on = built(|_, _| 0.0, &nodes, &ways, HeightSolve::Joints);
    let missing = PIPE_ROOM_M - room(&on, 0);
    assert!(missing > 0.3, "{missing:.2}");
    let told = told(&on);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0]
            .message
            .contains(&format!("{missing:.1} m of height"))
            && told[0].message.contains("lake"),
        "{}",
        told[0].message
    );
}
