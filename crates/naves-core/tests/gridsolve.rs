// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The grid height solve: the corridor of a road's surroundings, and the rules a road asks of it.

#![expect(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test helper code; a helper whose map or size does not fit must fail loudly"
)]

use std::collections::{BTreeMap, BTreeSet};

use naves_core::catalog::Family;
use naves_core::conform::CUT_SLOPE;
use naves_core::gridsolve::{
    GridInput, GridSolveError, GridSolved, SlackRule, UsedSlack, corridor, corridor_limited,
    solve_grid, solve_grid_with,
};
use naves_core::heightmap::Heightmap;
use naves_core::junctions::find_junctions;
use naves_core::limits::{CROSS_FALL_LIMIT, grade_aim, grade_ceiling};
use naves_core::profile::RoadStrip;
use naves_core::qp;
use naves_core::roadfit::Pose;
use naves_core::roadnet::RoadGraph;
use naves_core::roadplace::{PlacedKind, PlacedNetwork, PlacedRoad, Slot};
use naves_core::sideslope::side_slopes;

/// The terrain cell the tests build their maps with, in metres.
const CELL_M: f32 = 4.0;

/// A flat map of `size` vertices a side, `size` cells across.
fn flat(size: u32) -> Heightmap {
    let vertices = usize::try_from(size).unwrap() * usize::try_from(size).unwrap();
    Heightmap {
        size,
        cell_m: CELL_M,
        h: vec![100.0; vertices],
    }
}

/// A strip through `joints` (x, y), `half_width` m to each side, on the ground at 100 m.
fn strip(joints: &[(f64, f64)], half_width: f64) -> RoadStrip {
    RoadStrip {
        slots: (0..joints.len().saturating_sub(1)).collect(),
        joints: joints.iter().map(|&(x, y)| (x, y, 100.0)).collect(),
        bridge: Vec::new(),
        junction: Vec::new(),
        side_slope: Vec::new(),
        half_width,
        rank: 1,
    }
}

/// Distance from `p` to the closed segment `a`–`b`, in metres.
fn distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))
}

/// The flat index into `h` of vertex (`col`, `row`) on a grid `size` vertices a side.
fn index(size: u32, col: u32, row: u32) -> usize {
    usize::try_from(row).unwrap() * usize::try_from(size).unwrap() + usize::try_from(col).unwrap()
}

/// Position of vertex (`col`, `row`) in map metres.
fn position(col: u32, row: u32) -> (f64, f64) {
    (
        f64::from(col) * f64::from(CELL_M),
        f64::from(row) * f64::from(CELL_M),
    )
}

/// The 40 m road along y = 128 of a 64 vertex map, half width 3 m: its corridor reaches 3 m plus the margin of
/// three 4 m cells, so 15 m.
fn straight_road() -> RoadStrip {
    strip(&[(100.0, 128.0), (140.0, 128.0)], 3.0)
}

#[test]
fn a_straight_road_covers_its_footprint_and_margin() {
    let size = 64;
    let base = flat(size);
    let corridor = corridor(&base, &[straight_road()], &[]).unwrap();
    let radius = 15.0;
    let mut expected = 0;
    for row in 0..size {
        for col in 0..size {
            let at = position(col, row);
            let d = distance(at, (100.0, 128.0), (140.0, 128.0));
            let unknown = corridor.unknown_of.contains_key(&index(size, col, row));
            if d <= radius {
                expected += 1;
                assert!(unknown, "vertex {col},{row} at {d} m is not an unknown");
            }
            if d > radius + f64::from(CELL_M) {
                assert!(!unknown, "vertex {col},{row} at {d} m is in the corridor");
            }
        }
    }
    assert_eq!(corridor.vertices.len(), expected);
    assert!(corridor.fixed.is_empty(), "{:?}", corridor.fixed);
    let no_edge = corridor.edge.is_empty();
    assert!(!no_edge, "a road inside the map has no corridor edge");
    for &unknown in &corridor.edge {
        let h = corridor.vertices.get(unknown).copied().unwrap();
        let col = u32::try_from(h % usize::try_from(size).unwrap()).unwrap();
        let row = u32::try_from(h / usize::try_from(size).unwrap()).unwrap();
        let d = distance(position(col, row), (100.0, 128.0), (140.0, 128.0));
        assert!(
            d > 11.0,
            "edge vertex {col},{row} is only {d} m from the road"
        );
    }
}

#[test]
fn a_road_on_the_map_edge_clips_its_corridor() {
    let size = 64;
    let base = flat(size);
    let road = strip(&[(40.0, 2.0), (200.0, 2.0)], 3.0);
    let corridor = corridor(&base, &[road], &[]).unwrap();
    let no_corridor = corridor.vertices.is_empty();
    assert!(!no_corridor, "the road along the map edge has no corridor");
    assert!(corridor.vertices.iter().all(|&h| h < base.h.len()));
    let edge: BTreeSet<usize> = corridor.edge.iter().copied().collect();
    assert_eq!(edge.len(), corridor.edge.len());
    let mut on_row_zero = 0;
    for col in 0..size {
        let Some(&unknown) = corridor.unknown_of.get(&index(size, col, 0)) else {
            continue;
        };
        on_row_zero += 1;
        assert!(
            edge.contains(&unknown),
            "vertex {col},0 is no edge of the corridor"
        );
    }
    assert!(on_row_zero > 0);
}

#[test]
fn overlapping_corridors_share_vertices() {
    let size = 64;
    let base = flat(size);
    // two parallel roads 10 m apart: their corridors of 15 m reach over each other
    let roads = [
        strip(&[(100.0, 128.0), (140.0, 128.0)], 3.0),
        strip(&[(100.0, 138.0), (140.0, 138.0)], 3.0),
    ];
    let corridor = corridor(&base, &roads, &[]).unwrap();
    let mut union = BTreeSet::new();
    for row in 0..size {
        for col in 0..size {
            let at = position(col, row);
            let near = distance(at, (100.0, 128.0), (140.0, 128.0)) <= 15.0
                || distance(at, (100.0, 138.0), (140.0, 138.0)) <= 15.0;
            if near {
                union.insert(index(size, col, row));
            }
        }
    }
    assert_eq!(corridor.vertices, union.iter().copied().collect::<Vec<_>>());
    let mut sorted = corridor.vertices.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, corridor.vertices, "not sorted or not unique");
    assert_eq!(corridor.unknown_of.len(), corridor.vertices.len());
    for (k, &h) in corridor.vertices.iter().enumerate() {
        assert_eq!(corridor.unknown_of.get(&h), Some(&k));
    }
    assert_eq!(
        corridor.unknown_of,
        corridor
            .vertices
            .iter()
            .enumerate()
            .map(|(k, &h)| (h, k))
            .collect::<BTreeMap<usize, usize>>()
    );
}

#[test]
fn nan_ground_in_a_corridor_is_an_error() {
    let size = 64;
    // 120 m east of the corner and on the road: vertex col 30, row 32
    let under = index(size, 30, 32);
    let mut base = flat(size);
    base.h[under] = f32::NAN;
    match corridor(&base, &[straight_road()], &[]) {
        Err(GridSolveError::Invalid { what }) => {
            assert!(what.contains("col 30"), "{what}");
            assert!(what.contains("row 32"), "{what}");
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
    // a hole far away from every road is no business of the corridor
    let mut base = flat(size);
    base.h[index(size, 0, 0)] = f32::NAN;
    assert!(corridor(&base, &[straight_road()], &[]).is_ok());
}

#[test]
fn a_held_vertex_is_fixed_not_unknown() {
    let size = 64;
    let base = flat(size);
    let edits = index(size, 30, 32);
    let mut held = vec![false; base.h.len()];
    held[edits] = true;
    let corridor = corridor(&base, &[straight_road()], &held).unwrap();
    assert!(corridor.fixed.contains(&edits), "{:?}", corridor.fixed);
    assert!(!corridor.unknown_of.contains_key(&edits));
    assert!(!corridor.vertices.contains(&edits));
}

#[test]
fn a_bridge_segment_adds_no_footprint() {
    let size = 64;
    let base = flat(size);
    let mut road = strip(
        &[
            (100.0, 128.0),
            (140.0, 128.0),
            (180.0, 128.0),
            (220.0, 128.0),
        ],
        3.0,
    );
    road.bridge = vec![false, true, false];
    let corridor = corridor(&base, &[road], &[]).unwrap();
    // 15 m of margin on both roads, so everything between 155 m and 165 m (vertex columns 39 to 41) belongs to the
    // span and to no road of its own
    for col in 39..=41 {
        for row in 31..=33 {
            assert!(
                !corridor.unknown_of.contains_key(&index(size, col, row)),
                "vertex {col},{row} lies under the span only"
            );
        }
    }
    // the roads on both sides of the bridge still have their corridor
    assert!(corridor.unknown_of.contains_key(&index(size, 25, 32)));
    assert!(corridor.unknown_of.contains_key(&index(size, 55, 32)));
}

#[test]
fn too_many_unknowns_is_an_error() {
    let base = flat(64);
    match corridor_limited(&base, &[straight_road()], &[], 10) {
        Err(GridSolveError::TooLarge { unknowns, limit }) => {
            assert!(unknowns > limit, "{unknowns} vs {limit}");
            assert_eq!(limit, 10);
        }
        other => panic!("expected TooLarge, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The road rules (Task 4 of the grid height solve plan).
// ---------------------------------------------------------------------------------------------------------------

/// A terrain of `size` vertices, [`CELL_M`] metres apart, with height `f(x, y)`.
fn terrain(size: u32, f: impl Fn(f64, f64) -> f64) -> Heightmap {
    let mut h = Vec::new();
    for row in 0..size {
        for col in 0..size {
            h.push(f(
                f64::from(col) * f64::from(CELL_M),
                f64::from(row) * f64::from(CELL_M),
            ) as f32);
        }
    }
    Heightmap {
        size,
        cell_m: CELL_M,
        h,
    }
}

/// A terrain that rises by `grade` to the north.
fn plane(size: u32, grade: f64) -> Heightmap {
    terrain(size, move |_, y| 100.0 + grade * y)
}

fn piece(stretch: &str, index: u32, family: Family, a: (f64, f64), b: (f64, f64)) -> PlacedRoad {
    let heading = (b.0 - a.0).atan2(b.1 - a.1);
    PlacedRoad {
        slot: Slot {
            stretch: stretch.to_string(),
            index,
        },
        kind: PlacedKind::Piece,
        family,
        drivable: true,
        model: "m".to_string(),
        origin: Pose {
            x: a.0,
            y: a.1,
            heading,
        },
        start: Pose {
            x: a.0,
            y: a.1,
            heading,
        },
        end: Pose {
            x: b.0,
            y: b.1,
            heading,
        },
        width: 7.0,
        scale: 1.0,
        abreast: 1,
    }
}

/// A chain of 25 m pieces along the straight line from `a` to `b`.
fn straight(stretch: &str, family: Family, a: (f64, f64), b: (f64, f64)) -> Vec<PlacedRoad> {
    let length = (b.0 - a.0).hypot(b.1 - a.1);
    let n = (length / 25.0).ceil() as u32;
    (0..n)
        .map(|i| {
            let (t0, t1) = (f64::from(i) / f64::from(n), f64::from(i + 1) / f64::from(n));
            let p = |t: f64| (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
            piece(stretch, i, family, p(t0), p(t1))
        })
        .collect()
}

fn network(chains: Vec<Vec<PlacedRoad>>) -> PlacedNetwork {
    let mut net = PlacedNetwork::default();
    for chain in chains {
        let base = net.roads.len();
        net.chains.push((base..base + chain.len()).collect());
        net.roads.extend(chain);
    }
    net
}

/// The strips of `net` on `hm`, as the build gets them.
fn strips_of(net: &PlacedNetwork, hm: &Heightmap) -> Vec<RoadStrip> {
    naves_core::profile::solve_profiles(
        net,
        hm,
        &find_junctions(net, &RoadGraph::default(), hm),
        &side_slopes(net, hm),
    )
    .unwrap()
    .strips
}

/// The strips of `net` on `hm` and the solved terrain.
fn solve_net(hm: &Heightmap, net: &PlacedNetwork) -> GridSolved {
    let strips = strips_of(net, hm);
    solve_grid(&GridInput {
        base: hm,
        net,
        strips: &strips,
        held: &[],
    })
    .unwrap()
}

/// The vertices within `half_width` of the closed segment `a`–`b`.
fn footprint(size: u32, a: (f64, f64), b: (f64, f64), half_width: f64) -> BTreeSet<usize> {
    let mut set = BTreeSet::new();
    for row in 0..size {
        for col in 0..size {
            if distance(position(col, row), a, b) <= half_width {
                set.insert(index(size, col, row));
            }
        }
    }
    set
}

#[test]
fn a_road_on_gentle_ground_stays_on_the_ground() {
    let size = 64;
    let base = plane(size, 0.05);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (128.0, 50.0),
        (128.0, 200.0),
    )]);
    let result = solve_net(&base, &net);
    let mut worst: f64 = 0.0;
    for row in 0..size {
        for col in 0..size {
            let at = position(col, row);
            let moved =
                (result.heightmap.sample_game(at.0, at.1) - base.sample_game(at.0, at.1)).abs();
            worst = worst.max(moved);
        }
    }
    assert!(worst < 0.05, "the terrain moved by {worst} m");
    assert!(result.slacks.is_empty(), "{:?}", result.slacks);
}

#[test]
fn a_road_on_a_steep_slope_cuts_and_fills_within_the_bank_limits() {
    let size = 64;
    let grade = 0.18;
    let family = Family::Asf1;
    // limits.rs holds every asphalt family to a 0.27 ceiling (maintainer decision 2026-11-13, the plan still said
    // 10 %), so 18 % is inside the ceiling of every family: the slope is far steeper than what Asf1 aims at (0.08),
    // but the ground is a road this family can take, so no rule has to give way.
    assert!(grade_ceiling(family) > grade, "{}", grade_ceiling(family));
    assert!(grade_aim(family) < grade, "{}", grade_aim(family));
    let base = plane(size, grade);
    let net = network(vec![straight("a", family, (128.0, 50.0), (128.0, 200.0))]);
    let strips = strips_of(&net, &base);
    let result = solve_grid(&GridInput {
        base: &base,
        net: &net,
        strips: &strips,
        held: &[],
    })
    .unwrap();
    assert!(result.slacks.is_empty(), "{:?}", result.slacks);

    // the grade along the road, every half cell, read from the solved terrain
    let ceiling = grade_ceiling(family);
    let solved = &result.heightmap;
    let mut y = 50.0;
    while y + 2.0 <= 200.0 {
        let here = solved.sample_game(128.0, y);
        let there = solved.sample_game(128.0, y + 2.0);
        let found = (there - here).abs() / 2.0;
        assert!(found <= ceiling + 1e-3, "grade {found} at y {y}");
        y += 2.0;
    }

    // the banks: every pair of 4-neighbours outside the footprint
    let cell = f64::from(CELL_M);
    let foot = footprint(size, (128.0, 50.0), (128.0, 200.0), strips[0].half_width);
    for row in 0..size {
        for col in 0..size {
            let i = index(size, col, row);
            if foot.contains(&i) {
                continue;
            }
            for (dcol, drow) in [(1u32, 0u32), (0, 1)] {
                if col + dcol >= size || row + drow >= size {
                    continue;
                }
                let j = index(size, col + dcol, row + drow);
                if foot.contains(&j) {
                    continue;
                }
                let d = (f64::from(solved.h[j]) - f64::from(solved.h[i])).abs();
                assert!(
                    d <= CUT_SLOPE * cell + 1e-3,
                    "bank of {d} m between vertices {col},{row} and {},{}",
                    col + dcol,
                    row + drow
                );
            }
        }
    }
}

#[test]
fn an_impossible_grade_is_a_finding_not_a_failure() {
    // 40 % over 400 m: holding the 27 % ceiling leaves about 52 m to cut, more than the 40 m the corridor's margin
    // lets a cutting fall over, so the grade must give way somewhere.
    let size = 128;
    let base = plane(size, 0.40);
    let (from, to) = (50.0, 450.0);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (256.0, from),
        (256.0, to),
    )]);
    let strips = strips_of(&net, &base);
    let result = solve_grid(&GridInput {
        base: &base,
        net: &net,
        strips: &strips,
        held: &[],
    })
    .unwrap();
    let half_width = strips[0].half_width;
    let graded: Vec<&UsedSlack> = result
        .slacks
        .iter()
        .filter(|used| used.slack.rule == SlackRule::Grade)
        .collect();
    assert!(
        !graded.is_empty(),
        "no grade slack on a 40 % slope: {:?}",
        result.slacks
    );
    for used in graded {
        let at = used.slack.at;
        let on_road = distance(at, (256.0, from), (256.0, to));
        assert!(on_road <= half_width + 1.0, "{at:?} is {on_road} m off");
    }
}

#[test]
fn two_parallel_roads_at_different_heights_get_a_bank() {
    let size = 64;
    // south of the step the ground is at 100, north of it at 108, 8 m over 4 m in between
    let step = terrain(size, |_, y| {
        if y <= 116.0 {
            100.0
        } else if y >= 120.0 {
            108.0
        } else {
            100.0 + 8.0 * (y - 116.0) / 4.0
        }
    });
    let (south, north) = (112.0, 124.0);
    let net = network(vec![
        straight("a", Family::Asf2, (50.0, south), (200.0, south)),
        straight("b", Family::Asf2, (50.0, north), (200.0, north)),
    ]);
    let result = solve_net(&step, &net);
    // the pairs of 4-neighbours in the gap between the two roads, where the ground makes its 8 m step
    let cell = f64::from(CELL_M);
    let has_bank = result
        .slacks
        .iter()
        .any(|used| used.slack.rule == SlackRule::Bank);
    for col in 0..size {
        let south_row = 29;
        let north_row = 30;
        let i = index(size, col, south_row);
        let j = index(size, col, north_row);
        let d = (f64::from(result.heightmap.h[j]) - f64::from(result.heightmap.h[i])).abs();
        assert!(
            d <= CUT_SLOPE * cell + 1e-3 || has_bank,
            "the terrain jumps by {d} m between rows {south_row} and {north_row} at column {col}"
        );
    }
}

#[test]
fn the_lean_across_holds_on_a_side_slope() {
    let size = 64;
    let base = plane(size, 0.30);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (50.0, 128.0),
        (200.0, 128.0),
    )]);
    let strips = strips_of(&net, &base);
    let half_width = strips[0].half_width;
    // the ground leans more across the road than a car takes, so the solve has to work for this
    assert!(
        0.30 * 2.0 * half_width > CROSS_FALL_LIMIT,
        "the ground is already within the cross-fall limit"
    );
    let result = solve_grid(&GridInput {
        base: &base,
        net: &net,
        strips: &strips,
        held: &[],
    })
    .unwrap();
    let solved = &result.heightmap;
    // the road runs east, so its left is north: the samples are at y ± half width
    let mut x = 50.0;
    while x + 2.0 <= 200.0 {
        let left = solved.sample_game(x, 128.0 + half_width);
        let right = solved.sample_game(x, 128.0 - half_width);
        let lean = (left - right).abs() / (2.0 * half_width);
        assert!(lean <= CROSS_FALL_LIMIT + 1e-3, "lean {lean} at x {x}");
        x += 2.0;
    }
}

#[test]
fn solve_grid_with_reports_a_solver_failure() {
    let base = plane(64, 0.05);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (128.0, 50.0),
        (128.0, 200.0),
    )]);
    let strips = strips_of(&net, &base);
    let input = GridInput {
        base: &base,
        net: &net,
        strips: &strips,
        held: &[],
    };
    let failing = |_: &qp::Problem| {
        Err(qp::QpError::NotSolved {
            status: "InsufficientProgress".to_string(),
        })
    };
    match solve_grid_with(&input, &failing) {
        Err(GridSolveError::NotSolved(qp::QpError::NotSolved { status })) => {
            assert!(status.contains("InsufficientProgress"), "{status}");
        }
        other => panic!("expected NotSolved, got {other:?}"),
    }
    let short = |problem: &qp::Problem| Ok(vec![100.0; problem.unknowns.saturating_sub(1)]);
    match solve_grid_with(&input, &short) {
        Err(GridSolveError::Invalid { what }) => assert!(what.contains("values"), "{what}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn no_roads_leave_the_ground_as_it_is() {
    let base = plane(64, 0.05);
    let net = PlacedNetwork::default();
    let result = solve_grid(&GridInput {
        base: &base,
        net: &net,
        strips: &[],
        held: &[],
    })
    .unwrap();
    assert!(result.heightmap.h == base.h, "the terrain moved");
    assert!(result.slacks.is_empty(), "{:?}", result.slacks);
}
