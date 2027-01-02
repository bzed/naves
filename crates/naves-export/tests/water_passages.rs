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
use naves_core::culvert::PIPE_PRESET;
use naves_core::project::HeightSolve;
use naves_core::validate::{Rule, Violation};
use naves_core::water::crossings::CrossingKind;
use naves_core::water::passages::{PIPE_MIN_M, PIPE_ROOM_M};
use naves_core::water::wet::Sheets;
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
    built_on(1, ground, nodes, ways, solve)
}

/// [`built`] on a terrain of cells `coarser` times as wide.
fn built_on(
    coarser: u32,
    ground: impl Fn(f64, f64) -> f64,
    nodes: &[(i64, f64, f64)],
    ways: &[Way],
    solve: HeightSolve,
) -> Generated {
    let (_dir, env, proj) = setup();
    let mut p = project_on(&proj, ground, nodes, ways);
    p.grid.terrain_size /= coarser;
    p.grid.land_size /= coarser;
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

/// A pipe as it is laid: where its middle is, its heading, half its length and its width, and how high its lowest line lies.
#[derive(Debug, Clone, Copy)]
struct Laid {
    at: (f64, f64),
    heading: (f64, f64),
    half: f64,
    width: f64,
    bottom: f64,
}

/// The model of the fixture is 3.04 m long and 2.46 m wide, and its origin lies in its middle, 1.23 m over its lowest line.
const MODEL: (f64, f64, f64) = (3.04, 2.46, 1.23);

/// The pipes under the line of the way `way`.
fn pipes(built: &Generated, way: i64) -> Vec<Laid> {
    built
        .objects
        .iter()
        .zip(&built.heights)
        .filter(|(o, _)| {
            o.id.as_ref().is_some_and(|id| {
                id.preset == PIPE_PRESET && id.feature.starts_with(&format!("{way}:"))
            })
        })
        .map(|(o, height)| Laid {
            at: (o.x, o.y),
            heading: o.yaw.sin_cos(),
            half: MODEL.0 * o.scale / 2.0,
            width: MODEL.1 * o.scale,
            bottom: f64::from(*height) - MODEL.2 * o.scale,
        })
        .collect()
}

/// The two outer ends of a row of pipes, each `out` metres outside it, with the pipe it belongs to.
fn mouths(row: &[Laid], out: f64) -> [((f64, f64), Laid); 2] {
    let (first, last) = (row[0], row[row.len() - 1]);
    let end = |pipe: Laid, side: f64| {
        let along = side * (pipe.half + out);
        let at = (
            pipe.at.0 + pipe.heading.0 * along,
            pipe.at.1 + pipe.heading.1 * along,
        );
        (at, pipe)
    };
    [end(first, -1.0), end(last, 1.0)]
}

/// Fails where a row of pipes of `built` is shut at an end, or where no water is seen right outside it.
fn assert_flows(built: &Generated, row: &[Laid], what: &str) {
    assert!(!row.is_empty(), "{what}: no pipe");
    let sheets = Sheets::of(&water(built).sheets);
    for (at, pipe) in mouths(row, 0.3) {
        let ground = built.heightmap.sample_game(at.0, at.1);
        assert!(
            ground < pipe.bottom + pipe.width / 2.0 + 0.05,
            "{what}: {ground:.2} before a pipe at {:.2} of {:.2} m, {at:?}",
            pipe.bottom,
            pipe.width
        );
    }
    for (at, _) in mouths(row, 1.5) {
        let ground = built.heightmap.sample_game(at.0, at.1);
        assert!(
            sheets.at(at).is_some_and(|(surface, _)| surface > ground),
            "{what}: no water at {at:?}"
        );
    }
}

#[test]
fn a_stream_goes_on_behind_a_road_a_track_and_a_railway_through_a_pipe() {
    for solve in SOLVES {
        for line in [
            across("highway", "tertiary"),
            across("highway", "track"),
            across("railway", "rail"),
        ] {
            let what = format!("{line:?} {solve:?}");
            let nodes = [STREAM, ACROSS].concat();
            let on = built(|_, _| 0.0, &nodes, &[stream(), line], solve);
            let row = pipes(&on, 20);
            assert_flows(&on, &row, &what);
            // under the line there is a pipe, with its cover
            let at = water(&on).crossings[0].at;
            let under = row
                .iter()
                .any(|p| (p.at.0 - at.0).hypot(p.at.1 - at.1) <= p.half + 0.1);
            assert!(under, "{what}: {row:?}");
            for pipe in &row {
                assert!(pipe.width >= PIPE_MIN_M - 1e-6, "{what}: {pipe:?}");
            }
        }
    }
}

#[test]
fn a_bridge_of_the_map_over_a_small_stream_gets_its_pipe_where_the_bed_is() {
    // the road is 6 m of bridge on the map, and its stream 1 m wide on flat ground
    let nodes = [
        STREAM[0],
        STREAM[1],
        ACROSS[0],
        ACROSS[1],
        (5, 497.0, 500.0),
        (6, 503.0, 500.0),
    ];
    let road = [("highway", "track")];
    let bridge = vec![("highway", "track"), ("bridge", "yes"), ("layer", "1")];
    let ways = [
        stream(),
        (20, vec![3, 5], road.to_vec()),
        (21, vec![5, 6], bridge),
        (22, vec![6, 4], road.to_vec()),
    ];
    let on = built(|_, _| 0.0, &nodes, &ways, HeightSolve::Joints);
    let all: Vec<_> = (20..=22).flat_map(|way| pipes(&on, way)).collect();
    assert_flows(&on, &all, "the bridge");
    let of_all = on
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.preset == PIPE_PRESET));
    assert_eq!(of_all.count(), all.len(), "other pipes lie there too");
}

#[test]
fn a_stream_is_open_between_two_roads_that_are_thirty_metres_apart() {
    let nodes = [
        STREAM.as_slice(),
        &ACROSS,
        &[(5, 200.0, 530.0), (6, 800.0, 530.0)],
    ]
    .concat();
    let second = (21, vec![5, 6], vec![("highway", "tertiary")]);
    let ways = [stream(), across("highway", "tertiary"), second];
    let on = built(|_, _| 0.0, &nodes, &ways, HeightSolve::Joints);
    for way in [20, 21] {
        assert_flows(&on, &pipes(&on, way), &format!("road {way}"));
    }
    let sheets = Sheets::of(&water(&on).sheets);
    let crossings = &water(&on).crossings;
    let middle = (500.0, f64::midpoint(crossings[0].at.1, crossings[1].at.1));
    for off in [-3.0, 0.0, 3.0] {
        let at = (middle.0, middle.1 + off);
        let ground = on.heightmap.sample_game(at.0, at.1);
        assert!(
            sheets.at(at).is_some_and(|(surface, _)| surface > ground),
            "no water at {at:?}"
        );
    }
}

#[test]
fn a_stream_that_leaves_the_map_right_behind_a_road_gets_its_pipe() {
    let nodes = [
        (1, 500.0, 800.0),
        (2, 500.0, -40.0),
        (3, 200.0, 20.0),
        (4, 800.0, 20.0),
    ];
    let ways = [stream(), across("highway", "tertiary")];
    let on = built(|_, _| 0.0, &nodes, &ways, HeightSolve::Joints);
    // the water ends with the map, a few metres behind the road: the pipe goes as far
    let row = pipes(&on, 20);
    let end = *water(&on).network.reaches[0].points.last().unwrap();
    let [(above, _), (below, _)] = mouths(&row, 1.5);
    assert!((below.0 - end.0).hypot(below.1 - end.1) < 2.5, "{below:?}");
    let sheets = Sheets::of(&water(&on).sheets);
    let ground = on.heightmap.sample_game(above.0, above.1);
    assert!(
        sheets
            .at(above)
            .is_some_and(|(surface, _)| surface > ground),
        "no water at {above:?}"
    );
}

#[test]
fn without_water_on_the_map_the_water_stage_changes_nothing() {
    let (_dir, env, proj) = setup();
    let p = project_on(
        &proj,
        |x, _| x * 0.01,
        &ACROSS,
        &[across("highway", "tertiary")],
    );
    let of = |water: bool| {
        let stages = Stages {
            water,
            rail: true,
            ..Stages::NO_PLANTS
        };
        let on = generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap();
        (on.objects, on.heights, on.pitches, on.heightmap)
    };
    assert_eq!(of(true), of(false));
}

/// A stream that is a river from y = 350 on, a side stream that joins it there, and a road over both with the bridges
/// OpenStreetMap has for it.
fn valley_with_two_bridges() -> (Vec<(i64, f64, f64)>, Vec<Way>) {
    let nodes = vec![
        (1, 500.0, 800.0),
        (2, 500.0, 350.0),
        (3, 500.0, 200.0),
        (4, 650.0, 560.0),
        (5, 200.0, 500.0),
        (6, 495.0, 500.0),
        (7, 505.0, 500.0),
        (8, 602.0, 500.0),
        (9, 612.0, 500.0),
        (10, 800.0, 500.0),
    ];
    let road = || vec![("highway", "tertiary")];
    let bridge = || vec![("highway", "tertiary"), ("bridge", "yes"), ("layer", "1")];
    let ways = vec![
        (10, vec![1, 2], vec![("waterway", "stream")]),
        (11, vec![2, 3], vec![("waterway", "river")]),
        (12, vec![4, 2], vec![("waterway", "stream")]),
        (20, vec![5, 6], road()),
        (21, vec![6, 7], bridge()),
        (22, vec![7, 8], road()),
        (23, vec![8, 9], bridge()),
        (24, vec![9, 10], road()),
    ];
    (nodes, ways)
}

#[test]
fn the_upper_course_of_a_river_keeps_its_bridge_and_a_side_stream_gets_a_pipe() {
    let (nodes, ways) = valley_with_two_bridges();
    for solve in SOLVES {
        let on = built(|_, y| (y - 500.0) * 0.02, &nodes, &ways, solve);
        let crossing = |way: &str| {
            let water = water(&on);
            let on_it = |c: &&naves_core::water::crossings::WaterCrossing| {
                c.reach.starts_with(&format!("{way}#"))
            };
            water.crossings.iter().find(on_it).unwrap().clone()
        };
        let (main, side) = (crossing("10"), crossing("12"));
        assert_eq!(
            main.kind,
            CrossingKind::Bridge { added: false },
            "{solve:?}"
        );
        assert_eq!(side.kind, CrossingKind::Culvert, "{solve:?}");
        let all: Vec<Laid> = (20..=24).flat_map(|way| pipes(&on, way)).collect();
        assert_flows(&on, &all, &format!("the side stream {solve:?}"));
        for pipe in &all {
            assert!(
                (pipe.at.0 - main.at.0).abs() > 40.0,
                "{solve:?}: a pipe under the bridge {pipe:?}"
            );
        }
        // the water under the deck is open, and has come down for it instead of the road going up
        let sheets = Sheets::of(&water(&on).sheets);
        let ground = on.heightmap.sample_game(main.at.0, main.at.1);
        let (surface, _) = sheets.at(main.at).unwrap();
        assert!(surface > ground, "{solve:?}: {surface:.2} {ground:.2}");
        let room = on
            .violations
            .iter()
            .filter(|v| v.rule == Rule::WaterClearance)
            .filter_map(|v| {
                let (_, rest) = v.message.split_once("stands ")?;
                rest.split_once(" m")?.0.parse::<f64>().ok()
            })
            .fold(f64::INFINITY, f64::min);
        assert!(room > 0.45, "{solve:?}: {room:.2} m under the deck");
        // (the grid solve lifts every bridge over water by more than it is asked for, one over any water)
        if solve == HeightSolve::Joints {
            let before = f64::from(on.dem.sample(main.at.0, main.at.1).height);
            let raised = line_height(&on, main.at) - before;
            assert!(raised < 0.3, "raised {raised:.2} m");
        }
    }
}

#[test]
fn a_bridge_too_short_to_open_the_ground_under_it_stands_over_a_pipe() {
    // the road forks at both ends of the bridge, so that no model is longer than it, and on a terrain of 4 m a cell the
    // water, which crosses askew, finds no way beside the carriageways
    let nodes = [
        (1, 750.0, 750.0),
        (2, 350.0, 350.0),
        (3, 200.0, 200.0),
        (4, 200.0, 500.0),
        (5, 499.0, 500.0),
        (6, 501.0, 500.0),
        (7, 800.0, 500.0),
        (8, 480.0, 700.0),
        (9, 520.0, 300.0),
    ];
    let bridge = vec![("highway", "tertiary"), ("bridge", "yes"), ("layer", "1")];
    let ways: Vec<Way> = vec![
        (10, vec![1, 2], vec![("waterway", "stream")]),
        (11, vec![2, 3], vec![("waterway", "river")]),
        (20, vec![4, 5], vec![("highway", "tertiary")]),
        (21, vec![5, 6], bridge),
        (22, vec![6, 7], vec![("highway", "tertiary")]),
        (23, vec![5, 8], vec![("highway", "tertiary")]),
        (24, vec![6, 9], vec![("highway", "tertiary")]),
    ];
    for solve in SOLVES {
        let on = built_on(2, |_, y| (y - 500.0) * 0.02, &nodes, &ways, solve);
        let main = water(&on)
            .crossings
            .iter()
            .find(|c| c.reach.starts_with("10#"))
            .unwrap();
        assert_eq!(
            main.kind,
            CrossingKind::Bridge { added: false },
            "{solve:?}"
        );
        let row: Vec<Laid> = (20..=22).flat_map(|way| pipes(&on, way)).collect();
        assert_flows(&on, &row, &format!("{solve:?}"));
        let closed: Vec<_> = on
            .violations
            .iter()
            .filter(|v| v.rule == Rule::RiverClosed)
            .collect();
        assert!(closed.is_empty(), "{solve:?}: {closed:?}");
    }
}

#[test]
fn a_pipe_under_a_railway_bridge_lies_under_its_deck() {
    // a railway whose bridge is 2 m long: nothing can be opened under it, and the pipe has to go under the deck
    let nodes = [
        (1, 500.0, 750.0),
        (2, 500.0, 350.0),
        (3, 500.0, 200.0),
        (4, 200.0, 500.0),
        (5, 499.0, 500.0),
        (6, 501.0, 500.0),
        (7, 800.0, 500.0),
    ];
    let bridge = vec![("railway", "rail"), ("bridge", "yes"), ("layer", "1")];
    let ways: Vec<Way> = vec![
        (10, vec![1, 2], vec![("waterway", "stream")]),
        (11, vec![2, 3], vec![("waterway", "river")]),
        (20, vec![4, 5], vec![("railway", "rail")]),
        (21, vec![5, 6], bridge),
        (22, vec![6, 7], vec![("railway", "rail")]),
    ];
    for solve in SOLVES {
        let on = built(|_, y| (y - 500.0) * 0.02, &nodes, &ways, solve);
        let crossing = &water(&on).crossings[0];
        assert_eq!(
            crossing.kind,
            CrossingKind::Bridge { added: false },
            "{solve:?}"
        );
        let over = on
            .violations
            .iter()
            .filter(|v| v.rule == Rule::WaterClearance)
            .find_map(|v| {
                let (_, rest) = v.message.split_once("stands ")?;
                rest.split_once(" m")?.0.parse::<f64>().ok()
            })
            .unwrap();
        let surface = water(&on)
            .levels
            .bank_top(&crossing.reach, crossing.along_m)
            .unwrap()
            - naves_core::water::BANK_FREEBOARD_M;
        let row = pipes(&on, 21);
        assert_flows(&on, &row, &format!("{solve:?}"));
        for pipe in &row {
            if (pipe.at.1 - crossing.at.1).abs() > 2.0 {
                continue;
            }
            let top = pipe.bottom + pipe.width;
            assert!(
                top < surface + over + 0.05,
                "{solve:?}: a pipe up to {top:.2} under a deck at {:.2}",
                surface + over
            );
        }
    }
}

/// Turns the pipe of the fake game so that it lies along the x axis of its model.
fn turn_the_pipe(env: &naves_export::testing::FakeEnv) {
    let (r, half) = (1.23, 1.52);
    let corners: Vec<[f32; 3]> = [-half, half]
        .iter()
        .flat_map(|&x| [[x, -r, -r], [x, r, -r], [x, r, r], [x, -r, r]])
        .collect();
    let faces = [vec![0, 1, 2, 3], vec![4, 5, 6, 7]];
    let bytes = naves_formats::odol::synthetic::model_bytes_with_centre(
        &[],
        &corners,
        &faces,
        &[],
        naves_export::testing::SYNTHETIC_CENTRE,
    );
    let file = "pbo-trees/structures_industrial/Misc/Misc_Concretepipe.p3d";
    let file = env.root.join(file);
    assert!(file.is_file());
    std::fs::write(file, bytes).unwrap();
    env.repack().unwrap();
}

#[test]
fn a_pipe_that_lies_across_its_model_is_rolled_with_the_bed() {
    let (_dir, env, proj) = setup();
    turn_the_pipe(&env);
    let nodes = [STREAM, ACROSS].concat();
    let ways = [stream(), across("highway", "tertiary")];
    let p = project_on(&proj, |_, y| (y - 500.0) * 0.1, &nodes, &ways);
    let stages = Stages {
        water: true,
        ..Stages::NO_PLANTS
    };
    let on = generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap();
    let row: Vec<usize> = (0..on.objects.len())
        .filter(|&n| {
            let id = on.objects[n].id.as_ref();
            id.is_some_and(|id| id.preset == PIPE_PRESET && id.feature.starts_with("20:"))
        })
        .collect();
    assert!(row.len() > 1, "{row:?}");
    // the right side of the model points down the water, and lies lower by what the row falls
    let (first, last) = (row[0], row[row.len() - 1]);
    let down = (
        on.objects[last].x - on.objects[first].x,
        on.objects[last].y - on.objects[first].y,
    );
    let length = down.0.hypot(down.1);
    let fall = f64::from(on.heights[first] - on.heights[last]) / length;
    assert!(fall > 0.01, "{fall:.3}");
    for n in row {
        let right = (on.objects[n].yaw + std::f64::consts::FRAC_PI_2).sin_cos();
        let along = (right.0 * down.0 + right.1 * down.1) / length;
        assert!(along > 0.999, "{:?}", on.objects[n]);
        assert!((on.rolls[n].tan() - fall).abs() < 1e-3, "{}", on.rolls[n]);
        assert!(on.pitches[n].abs() < 1e-9, "{}", on.pitches[n]);
    }
}

#[test]
fn the_road_of_a_ford_never_takes_the_water_of_its_ford_down() {
    // where the places of the road lie along it depends on where its pieces begin
    for off in [0.0, 0.2, 0.4, 0.6, 0.8] {
        let mut nodes = STREAM.to_vec();
        nodes.extend([(3, 200.0 + off, 500.0), (4, 800.0, 500.0)]);
        let mut road = across("highway", "track");
        road.2.push(("ford", "yes"));
        let built = built(|_, _| 500.0, &nodes, &[stream(), road], HeightSolve::Joints);
        let water = water(&built);
        let [crossing] = water.crossings.as_slice() else {
            panic!("{:?}", water.crossings);
        };
        assert_eq!(crossing.kind, CrossingKind::Ford);
        let at = |along: f64| water.levels.bank_top(&crossing.reach, along).unwrap();
        let fallen = at(crossing.along_m - 50.0) - at(crossing.along_m);
        assert!(
            fallen.abs() < 0.01,
            "{off}: {fallen:.2} m lower at the ford"
        );
    }
}
