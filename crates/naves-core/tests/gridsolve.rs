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

use naves_core::bridgeground::BridgeSpan;
use naves_core::catalog::{Family, PartShape};
use naves_core::conform::{CUT_SLOPE, FILL_SLOPE, spans_above_underside};
use naves_core::gridsolve::constants::EQUAL_TOLERANCE_M;
use naves_core::gridsolve::{
    GridCrossing, GridFinding, GridInput, GridSolveError, GridSolved, SlackRule, UsedSlack,
    corridor, corridor_limited, solve_grid, solve_grid_with, violations,
};
use naves_core::heightmap::Heightmap;
use naves_core::junctions::{Junction, Junctions, find_junctions};
use naves_core::limits::{CROSS_FALL_LIMIT, grade_aim, grade_ceiling};
use naves_core::profile::{BRIDGE_CLEARANCE_M, RoadStrip};
use naves_core::qp;
use naves_core::roadfit::Pose;
use naves_core::roadnet::RoadGraph;
use naves_core::roadplace::{PlacedKind, PlacedNetwork, PlacedRoad, Slot};
use naves_core::sideslope::side_slopes;
use naves_core::validate::Rule;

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
    let corridor = corridor(&base, &[straight_road()], &[], &[]).unwrap();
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
    let corridor = corridor(&base, &[road], &[], &[]).unwrap();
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
    let corridor = corridor(&base, &roads, &[], &[]).unwrap();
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
    match corridor(&base, &[straight_road()], &[], &[]) {
        Err(GridSolveError::Invalid { what }) => {
            assert!(what.contains("col 30"), "{what}");
            assert!(what.contains("row 32"), "{what}");
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
    // a hole far away from every road is no business of the corridor
    let mut base = flat(size);
    base.h[index(size, 0, 0)] = f32::NAN;
    assert!(corridor(&base, &[straight_road()], &[], &[]).is_ok());
}

#[test]
fn a_held_vertex_is_fixed_not_unknown() {
    let size = 64;
    let base = flat(size);
    let edits = index(size, 30, 32);
    let mut held = vec![false; base.h.len()];
    held[edits] = true;
    let corridor = corridor(&base, &[straight_road()], &[], &held).unwrap();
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
    let corridor = corridor(&base, &[road], &[], &[]).unwrap();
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
    match corridor_limited(&base, &[straight_road()], &[], &[], 10) {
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

/// No junctions: what the tasks before Task 5 pass.
static EMPTY_JUNCTIONS: Junctions = Junctions {
    rings: Vec::new(),
    lots: Vec::new(),
    points: Vec::new(),
    links: Vec::new(),
    unresolved: Vec::new(),
    bridge_lines: Vec::new(),
};

/// No water anywhere: the water level test of a dry map.
fn dry(_: f64, _: f64) -> Option<f64> {
    None
}

/// The input of the grid height solve with no junctions, spans, crossings and no water.
fn plain_input<'a>(
    base: &'a Heightmap,
    net: &'a PlacedNetwork,
    strips: &'a [RoadStrip],
    held: &'a [bool],
) -> GridInput<'a> {
    GridInput {
        base,
        net,
        strips,
        held,
        water_held: &[],
        junctions: &EMPTY_JUNCTIONS,
        spans: &[],
        crossings: &[],
        ties: &[],
        banks: &[],
        water_level: &dry,
    }
}

/// The strips of `net` on `hm` and the solved terrain.
fn solve_net(hm: &Heightmap, net: &PlacedNetwork) -> GridSolved {
    let strips = strips_of(net, hm);
    solve_grid(&plain_input(hm, net, &strips, &[])).unwrap()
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
    let result = solve_grid(&plain_input(&base, &net, &strips, &[])).unwrap();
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
    let result = solve_grid(&plain_input(&base, &net, &strips, &[])).unwrap();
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
fn a_step_the_ground_has_between_two_roads_is_no_bank() {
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
    // the two roads stand on two levels the ground itself makes, so the step between them is no bank the solve had
    // to give way on, and it makes nothing steeper than that
    let banks: Vec<&UsedSlack> = result
        .slacks
        .iter()
        .filter(|used| used.slack.rule == SlackRule::Bank)
        .collect();
    assert!(banks.is_empty(), "{banks:?}");
    let cell = f64::from(CELL_M);
    let (south_row, north_row) = (29, 30);
    for col in 0..size {
        let i = index(size, col, south_row);
        let j = index(size, col, north_row);
        let found = (f64::from(step.h[j]) - f64::from(step.h[i])).abs();
        let d = (f64::from(result.heightmap.h[j]) - f64::from(result.heightmap.h[i])).abs();
        assert!(
            d <= (CUT_SLOPE * cell).max(found) + 1e-3,
            "the terrain jumps by {d} m between rows {south_row} and {north_row} at column {col}, the ground by \
             {found} m"
        );
    }
}

#[test]
fn a_cliff_beside_a_road_is_left_alone() {
    let size = 64;
    // flat ground under and beside the road, and a natural cliff of 6 m between y = 136 and y = 140: five metres
    // beyond the road's edge at y = 131, and well inside the corridor of 15.5 m
    let gap = 6.0;
    let base = terrain(size, |_, y| if y <= 136.0 { 100.0 } else { 100.0 + gap });
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (100.0, 128.0),
        (200.0, 128.0),
    )]);
    let corridor = corridor(&base, &strips_of(&net, &base), &[], &[]).unwrap();
    let result = solve_net(&base, &net);

    // the two rows of the cliff: what was flat before it, and the ground above
    let mut checked = 0;
    for &vertex in &corridor.vertices {
        let row = u32::try_from(vertex / usize::try_from(size).unwrap()).unwrap();
        if row != 34 && row != 35 {
            continue;
        }
        checked += 1;
        let moved = f64::from(result.heightmap.h[vertex]) - f64::from(base.h[vertex]);
        assert!(
            moved.abs() <= 0.05,
            "the natural ground at row {row} moved by {moved} m"
        );
    }
    assert!(checked > 0, "no cliff vertex inside the corridor");
    // nothing about the cliff is a bank the solve had to give way on
    let banks: Vec<&UsedSlack> = result
        .slacks
        .iter()
        .filter(|used| used.slack.rule == SlackRule::Bank)
        .collect();
    assert!(banks.is_empty(), "{banks:?}");
    assert!(
        result
            .findings
            .iter()
            .all(|finding| finding.rule != Rule::BankTooSteep),
        "{:?}",
        result.findings
    );
}

#[test]
fn an_embankment_has_no_wall_beside_the_shoulder() {
    let size = 64;
    // a road held 5 m above the ground it found, with a half width of 4 m on 4 m cells: its edge lies on a row of
    // vertices, and the row beside it is the first one outside the road's footprint
    let road = strip_on(0, &[(100.0, 128.0, 105.0), (200.0, 128.0, 105.0)], &[], 4.0);
    let mut base = flat(size);
    let mut held = vec![false; base.h.len()];
    for col in 25..=50 {
        let centre = index(size, col, 32);
        base.h[centre] = 105.0;
        held[centre] = true;
    }
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (100.0, 128.0),
        (200.0, 128.0),
    )]);
    let roads = std::slice::from_ref(&road);
    let corridor = corridor(&base, roads, &[], &held).unwrap();
    let result = solve_grid(&plain_input(&base, &net, roads, &held)).unwrap();
    let foot = footprint_of(size, roads);
    let cell = f64::from(CELL_M);
    let banks: Vec<&UsedSlack> = result
        .slacks
        .iter()
        .filter(|used| used.slack.rule == SlackRule::Bank)
        .collect();

    // every pair of 4-neighbours with one vertex in the road's footprint and one outside it: the drop from the
    // shoulder is a bank, and the terrain may not fall away faster than the fill slope allows
    let n = usize::try_from(size).unwrap();
    let mut checked = 0;
    for &vertex in &corridor.vertices {
        let (col, row) = (vertex % n, vertex / n);
        for (dc, dr) in [(1usize, 0usize), (0, 1)] {
            let (jc, jr) = (col + dc, row + dr);
            if jc >= n || jr >= n {
                continue;
            }
            let other = jr * n + jc;
            if !corridor.unknown_of.contains_key(&other) && !corridor.fixed.contains(&other) {
                continue;
            }
            if foot.contains(&vertex) == foot.contains(&other) {
                continue;
            }
            checked += 1;
            let d = (f64::from(result.heightmap.h[other]) - f64::from(result.heightmap.h[vertex]))
                .abs();
            assert!(
                d <= FILL_SLOPE * cell + 0.01,
                "the terrain falls {d} m from the shoulder at ({}, {}) to ({}, {}), more than a fill may \
                 {banks:?}",
                col,
                row,
                col + dc,
                row + dr
            );
        }
    }
    assert!(
        checked > 0,
        "no vertex of the footprint has a neighbour outside it"
    );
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
    let result = solve_grid(&plain_input(&base, &net, &strips, &[])).unwrap();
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
fn a_road_across_a_slope_lies_level_across() {
    let size = 64;
    // the ground falls 15 % to the north, the road runs east across it: a road on a hillside, which a car needs
    // level across and the ground does not give level
    let base = plane(size, 0.15);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (50.0, 128.0),
        (200.0, 128.0),
    )]);
    let strips = strips_of(&net, &base);
    let half_width = strips[0].half_width;
    let result = solve_grid(&plain_input(&base, &net, &strips, &[])).unwrap();
    let solved = &result.heightmap;
    // the road runs east, so across it is north and south of y = 128
    let mut x = 60.0;
    let mut stations = 0;
    while x <= 190.0 {
        let left = solved.sample_game(x, 128.0 + half_width);
        let right = solved.sample_game(x, 128.0 - half_width);
        let lean = (right - left).abs() / (2.0 * half_width);
        assert!(lean < 0.02, "lean {lean} at x {x}");
        stations += 1;
        x += 10.0;
    }
    assert!(stations > 10, "{stations} stations");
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
    let input = plain_input(&base, &net, &strips, &[]);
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
    let result = solve_grid(&plain_input(&base, &net, &[], &[])).unwrap();
    assert!(result.heightmap.h == base.h, "the terrain moved");
    assert!(result.slacks.is_empty(), "{:?}", result.slacks);
}

// ---------------------------------------------------------------------------------------------------------------
// Junctions, decks, clearance, water and edits (Task 5 of the grid height solve plan).
// ---------------------------------------------------------------------------------------------------------------

/// A strip through `joints` (x, y, height), whose segments lie on the roads from slot `slot` on, with `bridge` per
/// segment.
fn strip_on(
    slot: usize,
    joints: &[(f64, f64, f64)],
    bridge: &[bool],
    half_width: f64,
) -> RoadStrip {
    RoadStrip {
        slots: (slot..slot + joints.len().saturating_sub(1)).collect(),
        joints: joints.to_vec(),
        bridge: bridge.to_vec(),
        junction: Vec::new(),
        side_slope: Vec::new(),
        half_width,
        rank: 1,
    }
}

/// A level bridge span from `first` to `second` (x, y, deck height), `half_width` m to each side, nothing hanging.
fn level_span(
    stretch: &str,
    first: (f64, f64, f64),
    second: (f64, f64, f64),
    half_width: f64,
) -> BridgeSpan {
    let length = (second.0 - first.0).hypot(second.1 - first.1);
    BridgeSpan {
        stretch: stretch.to_string(),
        first,
        second,
        shape: PartShape::level(length, 0.0, half_width),
        own_strips: Vec::new(),
    }
}

/// The map position of the vertex `vertex` of a map `size` vertices a side, as [`position`] gives it.
fn position_of(size: u32, vertex: usize) -> (f64, f64) {
    let n = usize::try_from(size).unwrap();
    position(
        u32::try_from(vertex % n).unwrap(),
        u32::try_from(vertex / n).unwrap(),
    )
}

/// The vertices of a map `size` vertices a side within the half width of a segment of `strips` that is no bridge.
fn footprint_of(size: u32, strips: &[RoadStrip]) -> BTreeSet<usize> {
    let mut set = BTreeSet::new();
    for strip in strips {
        for k in 0..strip.joints.len().saturating_sub(1) {
            let (Some(a), Some(b)) = (strip.joints.get(k), strip.joints.get(k + 1)) else {
                continue;
            };
            if strip.bridge.get(k) == Some(&true) {
                continue;
            }
            set.extend(footprint(size, (a.0, a.1), (b.0, b.1), strip.half_width));
        }
    }
    set
}

/// The least squares plane through the points `(at, z)`, as the function `(x, y) → z` about `origin`.
#[expect(
    clippy::indexing_slicing,
    reason = "the indices run over the three rows and columns of the normal equations of a plane"
)]
fn fit_plane(points: &[((f64, f64), f64)], origin: (f64, f64)) -> impl Fn((f64, f64)) -> f64 {
    let mut matrix = [[0.0_f64; 3]; 3];
    let mut moments = [0.0_f64; 3];
    for &(at, z) in points {
        let weights = [1.0, at.0 - origin.0, at.1 - origin.1];
        for row in 0..3 {
            for column in 0..3 {
                matrix[row][column] += weights[row] * weights[column];
            }
            moments[row] += weights[row] * z;
        }
    }
    let determinant = |of: [[f64; 3]; 3]| {
        of[0][0] * (of[1][1] * of[2][2] - of[1][2] * of[2][1])
            - of[0][1] * (of[1][0] * of[2][2] - of[1][2] * of[2][0])
            + of[0][2] * (of[1][0] * of[2][1] - of[1][1] * of[2][0])
    };
    let whole = determinant(matrix);
    let mut solved = [0.0_f64; 3];
    for unknown in 0..3 {
        let mut replaced = matrix;
        for row in 0..3 {
            replaced[row][unknown] = moments[row];
        }
        solved[unknown] = if whole.abs() > 1e-12 {
            determinant(replaced) / whole
        } else {
            0.0
        };
    }
    let [level, east, north] = solved;
    move |p: (f64, f64)| level + east * (p.0 - origin.0) + north * (p.1 - origin.1)
}

#[test]
fn a_t_junction_patch_is_planar() {
    let size = 64;
    // a ground that is nearly, but not quite, a plane: a bilinear twist of a few centimetres a cell
    let base = terrain(size, |x, y| 100.0 + 0.03 * x + 0.02 * y + 0.0004 * x * y);
    let net = network(vec![
        straight("a", Family::Asf3, (40.0, 128.0), (212.0, 128.0)),
        straight("b", Family::City, (128.0, 128.0), (128.0, 40.0)),
    ]);
    let found = find_junctions(&net, &RoadGraph::default(), &base);
    assert_eq!(found.points.len(), 1, "{:?}", found.points);
    // an end-on-road junction's patch is half the width of its widest road, which holds a single 4 m vertex: the
    // plane is written over a patch of three cells here, on the same junction
    let junctions = Junctions {
        points: vec![Junction {
            patch_m: 12.0,
            ..found.points[0].clone()
        }],
        ..found
    };
    let patch = &junctions.points[0];
    let strips = strips_of(&net, &base);
    let mut input = plain_input(&base, &net, &strips, &[]);
    input.junctions = &junctions;
    let result = solve_grid(&input).unwrap();

    let mut on_patch = Vec::new();
    for &vertex in &footprint_of(size, &strips) {
        let at = position_of(size, vertex);
        if (at.0 - patch.at.0).hypot(at.1 - patch.at.1) > patch.patch_m {
            continue;
        }
        on_patch.push((at, f64::from(result.heightmap.h[vertex])));
    }
    assert!(
        on_patch.len() >= 3,
        "{} vertices on the patch",
        on_patch.len()
    );
    let plane = fit_plane(&on_patch, patch.at);
    let worst = on_patch
        .iter()
        .map(|&(at, z)| (z - plane(at)).abs())
        .fold(0.0_f64, f64::max);
    assert!(
        worst <= 2.0 * EQUAL_TOLERANCE_M + 1e-6,
        "the patch misses its plane by {worst} m"
    );
    let flat: Vec<&UsedSlack> = result
        .slacks
        .iter()
        .filter(|used| used.slack.rule == SlackRule::FlatAcross)
        .collect();
    assert!(flat.is_empty(), "{flat:?}");
}

#[test]
fn a_deck_end_meets_the_terrain() {
    let size = 64;
    // the ground at 100, with a 10 m trench under the deck whose walls stand just inside its ends
    let base = terrain(
        size,
        |x, _| {
            if x > 142.0 && x < 178.0 { 90.0 } else { 100.0 }
        },
    );
    let net = network(vec![straight(
        "b",
        Family::Asf2,
        (100.0, 128.0),
        (220.0, 128.0),
    )]);
    let road = strip_on(
        0,
        &[
            (100.0, 128.0, 100.0),
            (140.0, 128.0, 100.0),
            (180.0, 128.0, 100.0),
            (220.0, 128.0, 100.0),
        ],
        &[false, true, false],
        3.5,
    );
    let span = level_span("b", (140.0, 128.0, 100.0), (180.0, 128.0, 100.0), 3.5);
    let roads = [road];
    let mut input = plain_input(&base, &net, &roads, &[]);
    input.spans = std::slice::from_ref(&span);
    let result = solve_grid(&input).unwrap();

    let deck = *result.decks.get("b").unwrap();
    for port in [span.first, span.second] {
        let terrain = result.heightmap.sample_game(port.0, port.1);
        assert!(
            (terrain - deck).abs() <= EQUAL_TOLERANCE_M + 1e-6,
            "the terrain at the port {port:?} is {terrain} m, the deck {deck} m"
        );
    }
}

#[test]
fn a_bridge_over_water_keeps_its_clearance_above_the_surface() {
    let base = flat(64);
    let net = network(vec![straight(
        "b",
        Family::Asf2,
        (100.0, 128.0),
        (180.0, 128.0),
    )]);
    let deck_road = strip_on(
        0,
        &[(100.0, 128.0, 100.0), (180.0, 128.0, 100.0)],
        &[true],
        3.5,
    );
    let span = level_span("b", (100.0, 128.0, 100.0), (180.0, 128.0, 100.0), 3.5);
    let crossing = GridCrossing {
        stretch: "b".to_string(),
        at: (140.0, 128.0),
        thickness: 1.0,
        wanted: 2.0,
        rail: false,
        level: Some(99.7),
    };
    let roads = [deck_road];
    let mut input = plain_input(&base, &net, &roads, &[]);
    input.spans = std::slice::from_ref(&span);
    input.crossings = std::slice::from_ref(&crossing);
    let result = solve_grid(&input).unwrap();
    let deck = *result.decks.get("b").unwrap();
    assert!(deck - 1.0 - 99.7 >= 2.0 - 1e-4, "the deck is at {deck} m");
}

#[test]
fn a_bridge_over_a_road_keeps_its_clearance() {
    let size = 64;
    let base = flat(size);
    // the road below runs north at x = 128, the bridge stretch east across it
    let net = network(vec![
        straight("a", Family::Asf2, (128.0, 40.0), (128.0, 212.0)),
        straight("b", Family::Asf2, (100.0, 128.0), (180.0, 128.0)),
    ]);
    let below = strip_on(0, &[(128.0, 40.0, 100.0), (128.0, 212.0, 100.0)], &[], 3.5);
    let deck_road = strip_on(
        net.chains[1][0],
        &[(100.0, 128.0, 102.0), (180.0, 128.0, 102.0)],
        &[true],
        3.5,
    );
    let span = level_span("b", (100.0, 128.0, 102.0), (180.0, 128.0, 102.0), 3.5);
    let crossing = GridCrossing {
        stretch: "b".to_string(),
        at: (128.0, 128.0),
        thickness: 1.0,
        wanted: naves_core::profile::BRIDGE_CLEARANCE_M,
        rail: false,
        level: None,
    };
    let roads = [below, deck_road];
    let mut input = plain_input(&base, &net, &roads, &[]);
    input.spans = std::slice::from_ref(&span);
    input.crossings = std::slice::from_ref(&crossing);
    let result = solve_grid(&input).unwrap();

    let deck = *result.decks.get("b").unwrap();
    let road = result.heightmap.sample_game(crossing.at.0, crossing.at.1);
    // the solved terrain is `f32`: a height of 100 m carries a few 1e-6 m of rounding, and the row holds the
    // clearance exactly, so the margin is what the heightmap can carry
    assert!(
        deck - 1.0 - road >= BRIDGE_CLEARANCE_M - 1e-4,
        "the deck at {deck} m leaves {} m over the road at {road} m",
        deck - 1.0 - road
    );
}

#[test]
fn a_road_beside_water_stays_above_it() {
    let size = 64;
    let base = flat(size);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (128.0, 40.0),
        (128.0, 212.0),
    )]);
    let road = strip_on(0, &[(128.0, 40.0, 100.0), (128.0, 212.0, 100.0)], &[], 3.5);
    let water = |x: f64, _: f64| (x > 120.0).then_some(101.0);
    let mut input = plain_input(&base, &net, std::slice::from_ref(&road), &[]);
    input.water_level = &water;
    let result = solve_grid(&input).unwrap();

    let mut checked = 0;
    for &vertex in &footprint_of(size, std::slice::from_ref(&road)) {
        let at = position_of(size, vertex);
        if at.0 <= 120.0 {
            continue;
        }
        checked += 1;
        let height = f64::from(result.heightmap.h[vertex]);
        assert!(
            height >= 101.0 - 1e-6,
            "the road at {at:?} is at {height} m, below the water"
        );
    }
    assert!(checked > 0, "no vertex of the road lies beside the water");
}

#[test]
fn a_held_vertex_is_not_raised_to_the_water_over_it() {
    // A bed the water dug is held below the surface on purpose, and hand-shaped ground is the user's: neither is raised
    // to the water over it (water plan Task 5, ruling I4). The road's other vertices beside the bed still are.
    let size = 64;
    let mut base = flat(size);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (128.0, 40.0),
        (128.0, 212.0),
    )]);
    let road = strip_on(0, &[(128.0, 40.0, 100.0), (128.0, 212.0, 100.0)], &[], 3.5);
    let water = |_: f64, _: f64| Some(101.0);
    let mut input = plain_input(&base, &net, std::slice::from_ref(&road), &[]);
    input.water_level = &water;
    let result = solve_grid(&input).unwrap();
    // everything is raised to the water without a held vertex
    for &vertex in &footprint_of(size, std::slice::from_ref(&road)) {
        assert!(
            f64::from(result.heightmap.h[vertex]) >= 101.0 - 1e-6,
            "the road at {:?} is below the water",
            position_of(size, vertex)
        );
    }
    // the bed keeps its own ground, 2 m under the water, wherever the water holds it
    let bed = index(size, 32, 30);
    base.h[bed] = 99.0;
    let mut held = vec![false; base.h.len()];
    held[bed] = true;
    let mut input = plain_input(&base, &net, std::slice::from_ref(&road), &held);
    input.water_level = &water;
    let result = solve_grid(&input).unwrap();
    assert!(
        (f64::from(result.heightmap.h[bed]) - 99.0).abs() < 1e-6,
        "the held bed is at {} m, not its own 99",
        result.heightmap.h[bed]
    );
    // and the water does not ask it to rise: no `road_in_water` finding stands at the bed itself (the vertex beside it,
    // which is nobody's, may still be short of the surface)
    let at_bed = naves_core::gridsolve::violations(&result.findings)
        .iter()
        .filter(|v| v.rule == naves_core::validate::Rule::RoadInWater)
        .any(|v| v.at == position_of(size, bed));
    assert!(
        !at_bed,
        "the water claimed the bed's own vertex: {:?}",
        naves_core::gridsolve::violations(&result.findings)
    );
}

#[test]
fn a_held_vertex_wins_and_the_slack_is_reported() {
    let size = 64;
    let mut base = flat(size);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (48.0, 128.0),
        (208.0, 128.0),
    )]);
    let road = strip_on(0, &[(48.0, 128.0, 100.0), (208.0, 128.0, 100.0)], &[], 3.5);
    // two vertices under the road's centre: (148, 128) is held 3 m above the ground, (144, 128) 3 m below it. A
    // road cannot take 6 m over the 4 m between two vertices that keep their height, so its rules have to give way
    let held_at = index(size, 37, 32);
    base.h[held_at] = 103.0;
    let step = index(size, 36, 32);
    base.h[step] = 97.0;
    let mut held = vec![false; base.h.len()];
    held[held_at] = true;
    held[step] = true;
    let result = solve_grid(&plain_input(
        &base,
        &net,
        std::slice::from_ref(&road),
        &held,
    ))
    .unwrap();

    assert_eq!(result.heightmap.h[held_at], 103.0);
    let near = result.slacks.iter().any(|used| {
        matches!(
            used.slack.rule,
            SlackRule::Grade | SlackRule::GradeBreak | SlackRule::Lean | SlackRule::FlatAcross
        ) && distance(used.slack.at, (148.0, 128.0), (148.0, 128.0)) <= 8.0
    });
    assert!(near, "{:?}", result.slacks);
}

#[test]
fn a_span_adds_the_ground_under_its_deck() {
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
    let span = level_span("deck", (140.0, 128.0, 100.0), (180.0, 128.0, 100.0), 3.0);
    let without = corridor(&base, std::slice::from_ref(&road), &[], &[]).unwrap();
    // vertex 40,32 is under the deck and on no road of its own
    let under = index(size, 40, 32);
    assert!(!without.unknown_of.contains_key(&under));
    let with = corridor(
        &base,
        std::slice::from_ref(&road),
        std::slice::from_ref(&span),
        &[],
    )
    .unwrap();
    assert!(with.unknown_of.contains_key(&under));
    // the corridor reaches the deck's half width plus three cells to each side of the span
    let radius = 3.0 + 3.0 * f64::from(CELL_M);
    for row in 0..size {
        for col in 0..size {
            let at = position(col, row);
            if distance(at, (140.0, 128.0), (180.0, 128.0)) <= radius {
                assert!(
                    with.unknown_of.contains_key(&index(size, col, row)),
                    "vertex {col},{row} within {radius} m of the span is no unknown"
                );
            }
        }
    }
}

#[test]
fn no_ground_stays_above_a_solved_deck() {
    let size = 64;
    // the ground rises towards the first, free end of the span and stands 4 m above the deck there, and it stands
    // above the underside along the whole deck, out to where the part reaches
    let base = terrain(size, |x, _| if x > 142.0 { 104.0 } else { 100.0 });
    let net = network(vec![straight(
        "b",
        Family::Asf2,
        (100.0, 128.0),
        (220.0, 128.0),
    )]);
    // the ports lie between two vertex lines, so the vertices just inside them are what the build's check sees
    let road = strip_on(
        0,
        &[
            (100.0, 128.0, 100.0),
            (142.0, 128.0, 100.0),
            (182.0, 128.0, 100.0),
            (220.0, 128.0, 100.0),
        ],
        &[false, true, false],
        3.0,
    );
    // a part whose geometry reaches 8 m to each side while its deck is 7 m wide: the build checks the ground within
    // the geometry's width, not only within the deck's
    let mut span = level_span("deck", (142.0, 128.0, 100.0), (182.0, 128.0, 100.0), 3.5);
    span.shape.underside.half_width = vec![8.0; span.shape.underside.half_width.len()];
    let roads = [road];
    let mut input = plain_input(&base, &net, &roads, &[]);
    input.spans = std::slice::from_ref(&span);
    let result = solve_grid(&input).unwrap();

    // the build's check, on the terrain the solve made and the deck it solved: level from the first port to the
    // second, as the solve reads a stretch
    let deck = *result.decks.get("deck").unwrap();
    let solved = BridgeSpan {
        first: (span.first.0, span.first.1, deck),
        second: (span.second.0, span.second.1, deck),
        ..span.clone()
    };
    let above = spans_above_underside(&result.heightmap, std::slice::from_ref(&solved));
    assert!(above.is_empty(), "the deck has ground in it: {above:?}");
}

// ---------------------------------------------------------------------------------------------------------------
// The solved terrain, its report and its findings (Task 6 of the grid height solve plan).
// ---------------------------------------------------------------------------------------------------------------

/// The 50 m square of the report that the map point `at` falls into.
fn square_of(at: (f64, f64)) -> (i64, i64) {
    ((at.0 / 50.0).floor() as i64, (at.1 / 50.0).floor() as i64)
}

/// The input of the 40 % slope of Task 4: a road that cannot keep its grade over 400 m, so its rules have to give
/// way.
fn impossible_grade() -> (Heightmap, PlacedNetwork, Vec<RoadStrip>) {
    let base = plane(128, 0.40);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (256.0, 50.0),
        (256.0, 450.0),
    )]);
    let strips = strips_of(&net, &base);
    (base, net, strips)
}

#[test]
fn solve_grid_is_byte_identical_across_runs() {
    let size = 128;
    // a junction of two roads on a slope: the same input, solved twice, is the same terrain and the same report
    let base = plane(size, 0.12);
    let net = network(vec![
        straight("a", Family::Asf3, (40.0, 128.0), (212.0, 128.0)),
        straight("b", Family::City, (128.0, 128.0), (128.0, 40.0)),
    ]);
    let strips = strips_of(&net, &base);
    let junctions = find_junctions(&net, &RoadGraph::default(), &base);
    let mut input = plain_input(&base, &net, &strips, &[]);
    input.junctions = &junctions;
    let first = solve_grid(&input).unwrap();
    let second = solve_grid(&input).unwrap();
    let once: Vec<u32> = first.heightmap.h.iter().map(|h| h.to_bits()).collect();
    let twice: Vec<u32> = second.heightmap.h.iter().map(|h| h.to_bits()).collect();
    assert_eq!(once, twice, "two runs of the same solve differ");
    assert_eq!(first.findings, second.findings);
    assert_eq!(first.decks, second.decks);
}

#[test]
fn vertices_outside_the_corridor_keep_the_ground() {
    let size = 128;
    let base = plane(size, 0.15);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (60.0, 100.0),
        (200.0, 160.0),
    )]);
    let strips = strips_of(&net, &base);
    let corridor = corridor(&base, &strips, &[], &[]).unwrap();
    let result = solve_grid(&plain_input(&base, &net, &strips, &[])).unwrap();
    let mut checked = 0;
    for row in 0..size {
        for col in 0..size {
            let vertex = index(size, col, row);
            if corridor.unknown_of.contains_key(&vertex) || corridor.fixed.contains(&vertex) {
                continue;
            }
            checked += 1;
            assert_eq!(
                result.heightmap.h[vertex].to_bits(),
                base.h[vertex].to_bits(),
                "vertex {col},{row} outside the corridor moved"
            );
        }
    }
    assert!(checked > 0, "no vertex outside the corridor");
}

#[test]
fn profiles_follow_the_solved_terrain() {
    let size = 128;
    let base = plane(size, 0.10);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (40.0, 100.0),
        (200.0, 180.0),
    )]);
    let strips = strips_of(&net, &base);
    let result = solve_grid(&plain_input(&base, &net, &strips, &[])).unwrap();
    assert_eq!(result.profiles.strips.len(), strips.len());
    let mut checked = 0;
    for (solved, given) in result.profiles.strips.iter().zip(strips.iter()) {
        assert_eq!(solved.joints.len(), given.joints.len());
        for (joint, input) in solved.joints.iter().zip(given.joints.iter()) {
            assert_eq!(joint.0.to_bits(), input.0.to_bits(), "a joint's x moved");
            assert_eq!(joint.1.to_bits(), input.1.to_bits(), "a joint's y moved");
            let sampled = result.heightmap.sample_game(joint.0, joint.1);
            assert!(
                (joint.2 - sampled).abs() <= 1e-9,
                "joint ({}, {}) is at {} m, the solved terrain at {sampled} m",
                joint.0,
                joint.1,
                joint.2
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "no joint of the strips");
}

#[test]
fn a_solver_failure_is_not_solved_error() {
    let base = plane(64, 0.05);
    let net = network(vec![straight(
        "a",
        Family::Asf2,
        (128.0, 50.0),
        (128.0, 200.0),
    )]);
    let strips = strips_of(&net, &base);
    let input = plain_input(&base, &net, &strips, &[]);
    let failing = |_: &qp::Problem| {
        Err(qp::QpError::NotSolved {
            status: "test".to_string(),
        })
    };
    match solve_grid_with(&input, &failing) {
        Err(GridSolveError::NotSolved(qp::QpError::NotSolved { status })) => {
            assert_eq!(status, "test");
        }
        other => panic!("expected NotSolved, got {other:?}"),
    }
}

#[test]
fn slacks_are_merged_per_square_and_rule() {
    let (base, net, strips) = impossible_grade();
    let result = solve_grid(&plain_input(&base, &net, &strips, &[])).unwrap();
    let graded: Vec<&UsedSlack> = result
        .slacks
        .iter()
        .filter(|used| used.slack.rule == SlackRule::Grade)
        .collect();
    assert!(
        graded.len() > 1,
        "a single grade slack cannot show the merge: {:?}",
        result.slacks
    );
    let mut largest: BTreeMap<(i64, i64), f64> = BTreeMap::new();
    for used in &graded {
        let square = square_of(used.slack.at);
        let entry = largest.entry(square).or_insert(f64::NEG_INFINITY);
        *entry = entry.max(used.amount);
    }
    let found: Vec<&GridFinding> = result
        .findings
        .iter()
        .filter(|finding| finding.rule == Rule::RoadGrade)
        .collect();
    assert!(!found.is_empty(), "{:?}", result.findings);
    let mut squares = BTreeSet::new();
    for finding in &found {
        let square = square_of(finding.at);
        assert!(
            squares.insert(square),
            "two RoadGrade findings in the square {square:?}"
        );
        let Some(most) = largest.get(&square) else {
            panic!("a finding in {square:?} where no grade slack is");
        };
        assert_eq!(
            finding.amount, *most,
            "the finding in {square:?} is not the largest slack of its square"
        );
    }
    assert!(
        squares.len() < graded.len(),
        "{} findings for {} grade slacks: nothing was merged",
        squares.len(),
        graded.len()
    );
}

#[test]
fn bank_too_steep_has_its_id() {
    assert_eq!(Rule::BankTooSteep.id(), "bank_too_steep");
    assert!(Rule::ALL.contains(&Rule::BankTooSteep));
    let ids: BTreeSet<&str> = Rule::ALL.iter().map(|rule| rule.id()).collect();
    assert_eq!(ids.len(), Rule::ALL.len(), "two rules share an id");
}

#[test]
fn findings_become_violations() {
    let (base, net, strips) = impossible_grade();
    let result = solve_grid(&plain_input(&base, &net, &strips, &[])).unwrap();
    assert!(!result.findings.is_empty(), "no findings on a 40 % slope");
    let reported = violations(&result.findings);
    assert_eq!(reported.len(), result.findings.len());
    for (violation, finding) in reported.iter().zip(result.findings.iter()) {
        assert_eq!(violation.rule, finding.rule);
        assert_eq!(violation.at, finding.at);
        assert!(
            violation
                .message
                .starts_with("The grid height solve could not"),
            "{}",
            violation.message
        );
    }
    // a grade finding says how far over the ceiling it is, in per cent, and names its road
    let grade = reported
        .iter()
        .find(|violation| violation.rule == Rule::RoadGrade);
    let Some(grade) = grade else {
        panic!("no grade violation among {:?}", result.findings);
    };
    assert!(grade.message.contains('%'), "{}", grade.message);
    assert!(grade.message.contains("road a"), "{}", grade.message);
}

#[test]
fn profiles_take_the_deck_level_at_a_deck_port() {
    // the bridge over a road of Task 5: the joints at the ends of the deck are on its level, the road below keeps
    // what the terrain says, and the clearance is measured on the solved terrain
    let size = 64;
    let base = flat(size);
    let net = network(vec![
        straight("a", Family::Asf2, (128.0, 40.0), (128.0, 212.0)),
        straight("b", Family::Asf2, (100.0, 128.0), (180.0, 128.0)),
    ]);
    let below = strip_on(0, &[(128.0, 40.0, 100.0), (128.0, 212.0, 100.0)], &[], 3.5);
    let deck_road = strip_on(
        net.chains[1][0],
        &[(100.0, 128.0, 102.0), (180.0, 128.0, 102.0)],
        &[true],
        3.5,
    );
    let span = level_span("b", (100.0, 128.0, 102.0), (180.0, 128.0, 102.0), 3.5);
    let crossing = GridCrossing {
        stretch: "b".to_string(),
        at: (128.0, 128.0),
        thickness: 1.0,
        wanted: naves_core::profile::BRIDGE_CLEARANCE_M,
        rail: false,
        level: None,
    };
    let roads = [below, deck_road];
    let mut input = plain_input(&base, &net, &roads, &[]);
    input.spans = std::slice::from_ref(&span);
    input.crossings = std::slice::from_ref(&crossing);
    let result = solve_grid(&input).unwrap();

    let deck = *result.decks.get("b").unwrap();
    for joint in &result.profiles.strips[1].joints {
        assert_eq!(joint.2, deck, "the joint at {joint:?} is not on the deck");
    }
    let sampled = result.heightmap.sample_game(128.0, 40.0);
    assert_eq!(result.profiles.strips[0].joints[0].2, sampled);
    assert_eq!(result.profiles.clearances.len(), 1);
    let clearance = &result.profiles.clearances[0];
    assert_eq!(clearance.at, crossing.at);
    assert_eq!(clearance.wanted, BRIDGE_CLEARANCE_M);
    let reached = deck - crossing.thickness - result.heightmap.sample_game(128.0, 128.0);
    assert_eq!(clearance.reached, reached);
    assert_eq!(result.profiles.excesses.len(), 0);
}

// ---------------------------------------------------------------------------------------------------------------
// Rails in the grid solve (Task 6 of the railways plan).
// ---------------------------------------------------------------------------------------------------------------

/// The grades of the solved terrain along the straight line `a`–`b`, sampled every `step` metres as the game reads it.
fn grades_along(solved: &Heightmap, a: (f64, f64), b: (f64, f64), step: f64) -> Vec<f64> {
    let length = (b.0 - a.0).hypot(b.1 - a.1);
    let n = (length / step).floor() as u32;
    let at = |k: u32| {
        let t = f64::from(k) * step / length;
        solved.sample_game(a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
    };
    (0..n).map(|k| (at(k + 1) - at(k)) / step).collect()
}

#[test]
fn a_rail_over_a_hill_keeps_its_grade_in_the_grid_solve() {
    let size = 128;
    let base = terrain(size, |x, y| {
        let d = ((x - 256.0).powi(2) + (y - 256.0).powi(2)).sqrt();
        10.0 * (-(d / 80.0).powi(2) / 2.0).exp()
    });
    let line = ((40.0, 256.0), (470.0, 256.0));
    let make = |family| network(vec![straight("a", family, line.0, line.1)]);
    let steepest = |net: &PlacedNetwork| {
        let solved = solve_net(&base, net);
        grades_along(&solved.heightmap, line.0, line.1, 5.0)
            .iter()
            .fold(0.0_f64, |m, g| m.max(g.abs()))
    };
    let rail = steepest(&make(Family::Rail));
    let road = steepest(&make(Family::Asf3));
    assert!(rail <= 0.04 + 5e-3, "the rail is {rail} steep");
    assert!(
        road > 0.05,
        "the road over the same hill is {road} steep: the hill is too gentle for this test"
    );
}

#[test]
fn the_rail_setting_is_the_grid_solves_limit() {
    let size = 128;
    let base = terrain(size, |x, _| {
        10.0 * (-((x - 256.0) / 80.0).powi(2) / 2.0).exp()
    });
    let line = ((40.0, 256.0), (470.0, 256.0));
    let mut net = network(vec![straight("a", Family::Rail, line.0, line.1)]);
    net.rail_max_grade = Some(0.02);
    let solved = solve_net(&base, &net);
    let steepest = grades_along(&solved.heightmap, line.0, line.1, 5.0)
        .iter()
        .fold(0.0_f64, |m, g| m.max(g.abs()));
    assert!(steepest <= 0.02 + 5e-3, "the rail is {steepest} steep");
}

#[test]
fn a_rail_on_a_hillside_does_not_lean_across() {
    let size = 64;
    // the ground falls 15 % to the north; a road may lean up to CROSS_FALL_LIMIT, a railway not at all
    let base = plane(size, 0.15);
    let lean_of = |family| {
        let net = network(vec![straight("a", family, (50.0, 128.0), (200.0, 128.0))]);
        let strips = strips_of(&net, &base);
        let half_width = strips[0].half_width;
        let solved = solve_grid(&plain_input(&base, &net, &strips, &[])).unwrap();
        let mut worst = 0.0_f64;
        let mut x = 60.0;
        while x <= 190.0 {
            let left = solved.heightmap.sample_game(x, 128.0 + half_width);
            let right = solved.heightmap.sample_game(x, 128.0 - half_width);
            worst = worst.max((right - left).abs() / (2.0 * half_width));
            x += 10.0;
        }
        worst
    };
    assert!(lean_of(Family::Rail) < 0.005, "{}", lean_of(Family::Rail));
}

#[test]
fn a_rail_keeps_its_grade_change_over_a_change_of_bed_width() {
    let size = 128;
    // a hill at the place where the bed gets wider
    let base = terrain(size, |x, _| 0.03 * (x - 250.0).max(0.0));
    let single = straight("a", Family::Rail, (40.0, 256.0), (250.0, 256.0));
    let mut double = straight("b", Family::Rail, (250.0, 256.0), (470.0, 256.0));
    for p in &mut double {
        p.width = 10.5;
    }
    let net = network(vec![single.into_iter().chain(double).collect()]);
    let solved = solve_net(&base, &net);
    // one strip over the whole line: the grade and the grade-change rows run over the change of width
    let strips = strips_of(&net, &base);
    assert_eq!(strips.len(), 1);
    let at_join = |solved: &Heightmap| {
        // the change of grade over the join, between the 25 m before and after it
        let g = |a: f64, b: f64| {
            (solved.sample_game(b, 256.0) - solved.sample_game(a, 256.0)) / (b - a)
        };
        (g(250.0, 262.5) - g(237.5, 250.0)).abs()
    };
    // the same line cut into two strips at the join, as it was given to the solve before: no row holds the change
    let cut: Vec<RoadStrip> = {
        let s = &strips[0];
        let k = s.slots.len() / 2;
        let part = |r: std::ops::Range<usize>| RoadStrip {
            slots: s.slots[r.clone()].to_vec(),
            joints: s.joints[r.start..=r.end].to_vec(),
            ..s.clone()
        };
        vec![part(0..k), part(k..s.slots.len())]
    };
    let cut_solved = solve_grid(&plain_input(&base, &net, &cut, &[])).unwrap();
    // the join is held to the limit with the whole strip, and the cut strips are no better than that
    assert!(
        at_join(&solved.heightmap) <= 0.005 + 2e-3,
        "change of grade over the join {}",
        at_join(&solved.heightmap)
    );
    assert!(at_join(&solved.heightmap) <= at_join(&cut_solved.heightmap) + 1e-6);
    let grades = grades_along(&solved.heightmap, (40.0, 256.0), (470.0, 256.0), 25.0);
    let change = grades
        .windows(2)
        .fold(0.0_f64, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(change <= 0.005 + 2e-3, "change of grade {change}");
    // the bed is held level across to the width of its piece: 10.5 m wide on the double side only
    let level = |x: f64, d: f64| {
        (solved.heightmap.sample_game(x, 256.0 + d) - solved.heightmap.sample_game(x, 256.0)).abs()
    };
    assert!(level(400.0, 5.0) < 0.05, "{}", level(400.0, 5.0));
    assert!(level(400.0, -5.0) < 0.05);
}

#[test]
fn a_rail_across_a_deep_valley_keeps_its_limits_where_a_road_gives_way() {
    let size = 128;
    // a valley 30 m deep and 80 m wide across the line: holding the grade means a fill of up to 30 m, earth the solve
    // would rather not move; a road gives its grade up, a railway holds it (the rail rows weigh more), and so does not
    // the path of an abandoned railway, which has a rail's limits but a road's weight
    let base = terrain(size, |x, _| {
        -30.0 * (-((x - 256.0) / 40.0).powi(2) / 2.0).exp()
    });
    let line = ((40.0, 256.0), (470.0, 256.0));
    let steepest = |family, path: bool| {
        let mut net = network(vec![straight("a", family, line.0, line.1)]);
        if path {
            net.path_roads = (0..net.roads.len()).collect();
        }
        let solved = solve_net(&base, &net);
        grades_along(&solved.heightmap, line.0, line.1, 5.0)
            .iter()
            .fold(0.0_f64, |m, g| m.max(g.abs()))
    };
    let rail = steepest(Family::Rail, false);
    assert!(rail <= 0.04 + 5e-3, "the rail is {rail} steep");
    let road = steepest(Family::Asf3, false);
    assert!(road > 0.05, "the road gives way: {road} steep");
    let path = steepest(Family::Rail, true);
    assert!(
        path > 0.05,
        "the path of an abandoned line gives way like a road: {path} steep"
    );
    // what the grade findings of a path are called: road_grade, not rail_grade
    let mut net = network(vec![straight("a", Family::Rail, line.0, line.1)]);
    net.path_roads = (0..net.roads.len()).collect();
    let found = solve_net(&base, &net).findings;
    assert!(found.iter().any(|f| f.rule == Rule::RoadGrade), "{found:?}");
    assert!(
        found
            .iter()
            .all(|f| f.rule != Rule::RailGrade && f.rule != Rule::RailGradeChange),
        "{found:?}"
    );
}

#[test]
fn the_solve_reports_its_status_and_iterations() {
    let base = terrain(128, |x, _| 0.01 * x);
    let net = network(vec![straight(
        "a",
        Family::Asf3,
        (40.0, 256.0),
        (470.0, 256.0),
    )]);
    let size = solve_net(&base, &net).size;
    assert!(size.iterations > 0, "{size:?}");
    assert!(!size.almost_solved, "{size:?}");
}

#[test]
fn the_branch_of_a_turnout_is_held_at_the_height_of_the_turnout_in_the_grid_solve() {
    use naves_core::profile::LevelTie;
    let size = 128;
    // the ground rises 30 % to the east: a rail is level across, so two rails 20 m apart want heights 6 m apart
    let base = terrain(size, |x, _| 0.3 * x);
    let net = network(vec![
        straight("a", Family::Rail, (100.0, 40.0), (100.0, 470.0)),
        straight("b", Family::Rail, (120.0, 200.0), (120.0, 470.0)),
    ]);
    let strips = strips_of(&net, &base);
    let tie = LevelTie {
        at: (120.0, 200.0),
        road: "a".to_string(),
        rail: "b".to_string(),
        rise: 0.0,
    };
    let gap = |ties: &[LevelTie]| {
        let mut input = plain_input(&base, &net, &strips, &[]);
        input.ties = ties;
        let solved = solve_grid(&input).unwrap();
        (solved.heightmap.sample_game(100.0, 200.0) - solved.heightmap.sample_game(120.0, 200.0))
            .abs()
    };
    let loose = gap(&[]);
    let held = gap(std::slice::from_ref(&tie));
    assert!(loose > 0.1, "untied {loose}");
    assert!(held < 0.1, "held {held}");
}

/// The bank ties of the grid height solve (spec 6.2): the terrain under two members side by side is at one height
/// where the slope between them has no room.
mod banks {
    use naves_core::corridor::{BankTie, Member, TieEnd, bank_ties, road_sided};
    use naves_core::gridsolve::GridInput;
    use naves_core::heightmap::Heightmap;
    use naves_core::junctions::Junctions;
    use naves_core::profile::{RoadStrip, is_rail_stretch, stretch_height_at};
    use naves_core::roadnet::NO_NODE;
    use naves_core::roadplace::PlacedNetwork;

    use super::{
        CELL_M, Family, GridSolved, Rule, SlackRule, network, solve_grid, straight, strips_of,
        violations,
    };

    /// The ends of a line that shares no node with another member.
    const NONE: [i64; 2] = [NO_NODE, NO_NODE];

    /// The terrain height of the hillside at (`x`, `y`): 40 % down to the north, 3 % along x.
    fn ground(x: f64, y: f64) -> f64 {
        260.0 - 0.4 * y - 0.03 * x
    }

    /// A terrain of `size` vertices a side at 260 m, falling 40 % to the north and 3 % to the east.
    fn hillside(size: u32) -> Heightmap {
        let cell = f64::from(CELL_M);
        let mut h = Vec::new();
        for row in 0..size {
            for col in 0..size {
                h.push(ground(f64::from(col) * cell, f64::from(row) * cell) as f32);
            }
        }
        Heightmap {
            size,
            cell_m: CELL_M,
            h,
        }
    }

    /// The track along y = 128 and the road along y = 137, 9 m apart, from x = 100 to x = 180.
    fn both() -> PlacedNetwork {
        network(vec![
            straight("rail/1", Family::Rail, (100.0, 128.0), (180.0, 128.0)),
            straight("road/1", Family::Asf3, (100.0, 137.0), (180.0, 137.0)),
        ])
    }

    /// The ties of the track and the road of [`both`], as the members of the corridor step make them.
    fn member_ties() -> Vec<BankTie> {
        bank_ties(&[
            Member::rail(
                "rail/1",
                vec![(100.0, 128.0), (180.0, 128.0)],
                NONE,
                7.0,
                115.0,
            ),
            Member::road(
                "road/1",
                vec![(100.0, 137.0), (180.0, 137.0)],
                NONE,
                7.0,
                12.0,
            ),
        ])
    }

    /// The ties as the build gives them to the grid solve: the road's height against the track's.
    fn road_sided_ties(
        net: &PlacedNetwork,
        strips: &[RoadStrip],
        banks: &[BankTie],
    ) -> Vec<BankTie> {
        road_sided(banks, &|id| is_rail_stretch(net, id), &|id, at| {
            stretch_height_at(net, strips, id, at)
        })
    }

    /// Every vertex of the 64-vertex test map: its index, x and y in metres.
    fn cells() -> impl Iterator<Item = (usize, f64, f64)> {
        (0..64_u32).flat_map(|row| {
            (0..64_u32).map(move |col| {
                let index = usize::try_from(row * 64 + col).unwrap();
                (index, f64::from(col) * 4.0, f64::from(row) * 4.0)
            })
        })
    }

    fn solve(
        base: &Heightmap,
        net: &PlacedNetwork,
        strips: &[RoadStrip],
        held: &[bool],
        banks: &[BankTie],
    ) -> GridSolved {
        solve_grid(&GridInput {
            base,
            net,
            strips,
            held,
            water_held: &[],
            junctions: &Junctions::default(),
            spans: &[],
            crossings: &[],
            ties: &[],
            banks,
            water_level: &|_, _| None,
        })
        .unwrap()
    }

    #[test]
    fn a_road_beside_a_track_on_a_hillside_comes_to_the_track_s_bench() {
        let base = hillside(64);
        let net = both();
        let strips = strips_of(&net, &base);
        let banks = road_sided_ties(&net, &strips, &member_ties());
        assert!(!banks.is_empty(), "the two run side by side");
        let solved = solve(&base, &net, &strips, &[], &banks);
        // the road comes to the height of the track at the tie (the band is 0 at 9 m), within what the end's snap to a
        // joint (3 % over 4 m) and the soft rows leave
        let mut held = 0;
        for tie in &banks {
            assert!(
                matches!(tie.b, TieEnd::Fixed(_)),
                "a rail-road tie is road-sided: {tie:?}"
            );
            let TieEnd::Fixed(rail) = tie.b else {
                continue;
            };
            let road = solved.heightmap.sample_game(tie.at_a.0, tie.at_a.1);
            if (road - rail).abs() <= tie.above_m.max(tie.below_m) + 0.25 {
                held += 1;
            }
        }
        assert!(held * 2 >= banks.len(), "{held} of {} ties", banks.len());
    }

    #[test]
    fn a_road_nine_metres_beside_a_graded_track_moves_no_cell_of_its_bed() {
        let base = hillside(64);
        let net = both();
        let strips = strips_of(&net, &base);
        let banks = road_sided_ties(&net, &strips, &member_ties());
        let with_road = solve(&base, &net, &strips, &[], &banks);
        // the track alone: its own network and its own strip, no ties
        let alone_net = network(vec![straight(
            "rail/1",
            Family::Rail,
            (100.0, 128.0),
            (180.0, 128.0),
        )]);
        let alone = solve(&base, &alone_net, &strips[..1], &[], &[]);
        let mut checked = 0;
        for (k, x, y) in cells() {
            // the bed: within its 3 m of the line, away from the two ends
            if (y - 128.0).abs() <= 3.0 && (110.0..=170.0).contains(&x) {
                let (with, without) = (with_road.heightmap.h[k], alone.heightmap.h[k]);
                assert!(
                    (with - without).abs() <= 0.01,
                    "the bed at ({x}, {y}) is {with} with the road and {without} without it"
                );
                checked += 1;
            }
        }
        assert!(checked >= 10, "{checked} cells of the bed");
    }

    #[test]
    fn a_road_that_cannot_move_beside_a_track_is_a_finding_that_says_so() {
        // the cells of the road are held at the ground: it cannot come to the track's height 3.6 m above it
        let base = hillside(64);
        let net = both();
        let strips = strips_of(&net, &base);
        let banks = road_sided_ties(&net, &strips, &member_ties());
        let mut held = vec![false; 64 * 64];
        for (k, x, y) in cells() {
            if (y - 137.0).abs() <= 9.0 && (90.0..=190.0).contains(&x) {
                held[k] = true;
            }
        }
        let solved = solve(&base, &net, &strips, &held, &banks);
        let used = solved
            .slacks
            .iter()
            .any(|used| used.slack.rule == SlackRule::BankTie && used.amount > 1.0);
        assert!(used, "{:?}", solved.slacks);
        let found: Vec<_> = violations(&solved.findings)
            .into_iter()
            .filter(|v| v.rule == Rule::RoadRailConflict)
            .collect();
        assert!(!found.is_empty(), "{:?}", solved.findings);
        assert!(
            found.iter().all(|v| v
                .message
                .contains("the road cannot come to the track's height")),
            "{found:?}"
        );
        // and the track stays where it was solved: its bed is the strip's height
        let rail_at = |x: f64| stretch_height_at(&net, &strips, "rail/1", (x, 128.0)).unwrap();
        let (col, row) = (30_usize, 32_usize);
        let got = f64::from(solved.heightmap.h[row * 64 + col]);
        assert!((got - rail_at(120.0)).abs() <= 0.01, "{got}");
    }

    #[test]
    fn a_water_tie_the_road_cannot_keep_is_a_water_finding_and_not_a_track_one() {
        // the cells of the road are held at the ground and the ties are the water's: the road cannot come to the bank
        // tops, and what the solve reports is the water's own rule in the water's own words, never the track's (water
        // plan Task 5, review finding N3)
        let base = hillside(64);
        let net = both();
        let strips = strips_of(&net, &base);
        let banks: Vec<BankTie> = road_sided_ties(&net, &strips, &member_ties())
            .into_iter()
            .map(|tie| BankTie { water: true, ..tie })
            .collect();
        assert!(!banks.is_empty(), "the two run side by side");
        let mut held = vec![false; 64 * 64];
        for (k, x, y) in cells() {
            if (y - 137.0).abs() <= 9.0 && (90.0..=190.0).contains(&x) {
                held[k] = true;
            }
        }
        let solved = solve(&base, &net, &strips, &held, &banks);
        let found: Vec<_> = violations(&solved.findings)
            .into_iter()
            .filter(|v| v.rule == Rule::RoadInWater)
            .collect();
        assert!(!found.is_empty(), "{:?}", solved.findings);
        assert!(
            found.iter().all(|v| v.message.contains("water")),
            "not the water's words: {found:?}"
        );
        assert!(
            violations(&solved.findings)
                .iter()
                .all(|v| v.rule != Rule::RoadRailConflict),
            "a water tie is reported as the track's: {:?}",
            solved.findings
        );
    }

    #[test]
    fn a_tie_end_with_no_joint_within_four_metres_is_dropped_as_in_the_joint_solve() {
        let base = hillside(64);
        let net = both();
        let strips = strips_of(&net, &base);
        // joints of the road are 20 m apart from x = 100; an end at x = 110 has none within 4 m
        let tie = |x: f64| BankTie {
            at_a: (x, 137.0),
            a: "road/1".to_owned(),
            at_b: (x, 128.0),
            b: TieEnd::Fixed(ground(x, 137.0) + 6.0),
            below_m: 0.0,
            above_m: 0.0,
            water: false,
            soft: false,
        };
        let far = solve(&base, &net, &strips, &[], &[tie(110.0)]);
        let alone = solve(&base, &net, &strips, &[], &[]);
        assert_eq!(far.heightmap.h, alone.heightmap.h);
        let near = solve(&base, &net, &strips, &[], &[tie(121.0)]);
        assert_ne!(near.heightmap.h, alone.heightmap.h);
    }

    #[test]
    fn a_water_tie_with_no_joint_within_four_metres_is_reported_as_in_the_joint_solve() {
        // the tie holds nothing for want of a joint, but the road at its place lies 6 m under the bank top of the water:
        // the joint solve says so (water plan Task 5, ruling I2), and so does the grid solve (fix round 3, item 6). A tie
        // that is no water's is dropped in silence in both
        let base = hillside(64);
        let net = both();
        let strips = strips_of(&net, &base);
        let tie = |water: bool| BankTie {
            at_a: (110.0, 137.0),
            a: "road/1".to_owned(),
            at_b: (110.0, 128.0),
            b: TieEnd::Fixed(ground(110.0, 137.0) + 6.0),
            below_m: 0.0,
            above_m: 0.0,
            water,
            soft: false,
        };
        let found = |water: bool| -> Vec<_> {
            violations(&solve(&base, &net, &strips, &[], &[tie(water)]).findings)
                .into_iter()
                .filter(|v| v.rule == Rule::RoadInWater)
                .collect()
        };
        let wet = found(true);
        assert_eq!(wet.len(), 1, "{wet:?}");
        assert!(
            (wet[0].at.0 - 110.0).abs() < 1e-9 && wet[0].message.contains("below it"),
            "{wet:?}"
        );
        assert_eq!(found(false), Vec::<_>::new());
    }

    #[test]
    fn a_road_over_a_level_crossing_meets_the_held_bed_without_a_finding() {
        // the road climbs 8 % along y across a track along x that the ground does not carry level: the bed is held at
        // the track's solved terrain, and the road meets it
        let mut base = hillside(64);
        for (k, x, y) in cells() {
            base.h[k] = (200.0 - 0.08 * y - 0.03 * x) as f32;
        }
        let net = network(vec![
            straight("rail/1", Family::Rail, (60.0, 128.0), (200.0, 128.0)),
            straight("road/1", Family::Asf3, (130.0, 60.0), (130.0, 200.0)),
        ]);
        let strips = strips_of(&net, &base);
        let solved = solve(&base, &net, &strips, &[], &[]);
        let near: Vec<_> = solved
            .slacks
            .iter()
            .filter(|used| {
                (used.slack.at.0 - 130.0).hypot(used.slack.at.1 - 128.0) < 20.0
                    && used.slack.rule != SlackRule::Bank
            })
            .collect();
        assert!(near.is_empty(), "{near:?}");
    }

    /// The solve of `net` with the water's level, the vertices it holds (`held`, which `water_held` is a subset of) and
    /// nothing else.
    fn solve_wet(
        base: &Heightmap,
        net: &PlacedNetwork,
        strips: &[RoadStrip],
        held: &[bool],
        water_held: &[bool],
        level: &dyn Fn(f64, f64) -> Option<f64>,
    ) -> GridSolved {
        solve_grid(&GridInput {
            base,
            net,
            strips,
            held,
            water_held,
            junctions: &Junctions::default(),
            spans: &[],
            crossings: &[],
            ties: &[],
            banks: &[],
            water_level: level,
        })
        .unwrap()
    }

    /// The most the terrain of `a` and `b` differ within 3 m of the track along y = 128 between x = 110 and x = 170.
    fn bed_difference(a: &GridSolved, b: &GridSolved) -> (f64, f64) {
        let mut worst = (0.0_f64, 0.0_f64);
        for (k, x, y) in cells() {
            if (y - 128.0).abs() <= 3.0 && (110.0..=170.0).contains(&x) {
                let d = f64::from(
                    (a.heightmap.h.get(k).unwrap() - b.heightmap.h.get(k).unwrap()).abs(),
                );
                if d > worst.0 {
                    worst = (d, x);
                }
            }
        }
        worst
    }

    #[test]
    fn a_track_takes_no_row_of_the_water_and_is_reported_under_it() {
        // the water stands 2 m over the ground the track lies on: a road is raised out of it, a track never gives way (the
        // maintainer's rule), so the solve leaves its bed alone and says where the water stands over it (water plan Task 5,
        // review finding I4, fix round 2 item 4c)
        let base = hillside(64);
        let net = network(vec![straight(
            "rail/1",
            Family::Rail,
            (100.0, 128.0),
            (180.0, 128.0),
        )]);
        let strips = strips_of(&net, &base);
        let dry = solve_wet(&base, &net, &strips, &[], &[], &|_, _| None);
        let level = |x: f64, y: f64| Some(ground(x, y) + 2.0);
        let wet = solve_wet(&base, &net, &strips, &[], &[], &level);
        let (difference, at) = bed_difference(&dry, &wet);
        assert!(
            difference <= 0.01,
            "the track's bed differs by {difference} m at x = {at} with the water"
        );
        assert!(
            wet.slacks
                .iter()
                .all(|used| used.slack.rule != SlackRule::Water),
            "the water bound the track: {:?}",
            wet.slacks
        );
        assert!(
            !wet.rails_in_water.is_empty(),
            "no place of the track under the water"
        );
        for place in &wet.rails_in_water {
            assert!(
                place.surface - place.height > 1.0,
                "the report says {place:?}: the water stands 2 m over the ground"
            );
        }
        let found = naves_core::gridsolve::rail_water_violations(&wet.rails_in_water);
        assert_eq!(found.len(), wet.rails_in_water.len());
        assert!(found.iter().all(|v| v.rule == Rule::RailInWater));
        assert!(dry.rails_in_water.is_empty(), "{:?}", dry.rails_in_water);
    }

    #[test]
    fn a_road_beside_the_track_still_keeps_out_of_the_water() {
        // the other half of the rule: the road is the one that gives way, the track beside it is not
        let base = hillside(64);
        let net = both();
        let strips = strips_of(&net, &base);
        let level = |x: f64, y: f64| Some(ground(x, y) + 2.0);
        let wet = solve_wet(&base, &net, &strips, &[], &[], &level);
        let bound = wet
            .slacks
            .iter()
            .filter(|used| used.slack.rule == SlackRule::Water)
            .count();
        let road = f64::from(wet.heightmap.h[34 * 64 + 40]);
        assert!(
            road >= ground(160.0, 136.0) + 2.0 - 0.01,
            "the road at 136 m is {road} m, under the water ({bound} water slacks)"
        );
        let dry = solve_wet(&base, &net, &strips, &[], &[], &|_, _| None);
        let (difference, at) = bed_difference(&dry, &wet);
        assert!(
            difference <= 0.01,
            "the track's bed differs by {difference} m at x = {at} beside a road in the water"
        );
    }

    /// The flags of the vertices the water holds under the track between x = 130 and x = 150, and the same as `held`.
    fn river_under_the_track() -> Vec<bool> {
        let mut flags = vec![false; 64 * 64];
        for (k, x, y) in cells() {
            if (y - 128.0).abs() <= 8.0 && (130.0..=150.0).contains(&x) {
                *flags.get_mut(k).unwrap() = true;
            }
        }
        flags
    }

    #[test]
    fn a_bed_the_water_holds_under_a_track_does_not_bend_the_track() {
        // a river bed across the track on a hillside: the vertices stay at the ground the solve reads, which the track
        // would cut or fill, so held they bent the track's own heights (the railways' own solve was given them too). The
        // track keeps its heights, with a road beside it and without
        let base = hillside(64);
        let held = river_under_the_track();
        for net in [
            both(),
            network(vec![straight(
                "rail/1",
                Family::Rail,
                (100.0, 128.0),
                (180.0, 128.0),
            )]),
        ] {
            let strips = strips_of(&net, &base);
            let dry = solve_wet(&base, &net, &strips, &[], &[], &|_, _| None);
            let wet = solve_wet(&base, &net, &strips, &held, &held, &|_, _| None);
            let (difference, at) = bed_difference(&dry, &wet);
            assert!(
                difference <= 0.01,
                "{} lines: the track's bed differs by {difference} m at x = {at} over a river bed",
                net.chains.len()
            );
        }
    }

    /// The flags of the vertices the water holds beside the track along y = 129, between x = 120 and x = 160: a river that
    /// runs parallel to it from y = 132 to y = 144. The first row of it, y = 132, is 3 m from the track, outside the 2.5 m of
    /// its bed, and a corner of the cells the track's bed crosses.
    fn river_beside_the_track() -> Vec<bool> {
        let mut flags = vec![false; 64 * 64];
        for (k, x, y) in cells() {
            if (132.0..=144.0).contains(&y) && (120.0..=160.0).contains(&x) {
                *flags.get_mut(k).unwrap() = true;
            }
        }
        flags
    }

    #[test]
    fn a_bed_the_water_holds_beside_a_track_does_not_bend_the_track() {
        // the track's height is read between the four corners of the cell it runs in: a corner that lies outside the half
        // width of its bed, but belongs to the river beside it, was held at its own ground and pulled the track to it (review
        // finding R2, 5 to 9 m on the map where a track ran along a river). Every corner of the cells the bed crosses is the
        // track's where the water holds one of them, so the track keeps its heights and the vertices round it follow
        let base = hillside(64);
        let held = river_beside_the_track();
        let net = network(vec![
            straight("rail/1", Family::Rail, (100.0, 129.0), (180.0, 129.0)),
            straight("road/1", Family::Asf3, (130.0, 60.0), (130.0, 200.0)),
        ]);
        let strips = strips_of(&net, &base);
        let dry = solve_wet(&base, &net, &strips, &[], &[], &|_, _| None);
        let wet = solve_wet(&base, &net, &strips, &held, &held, &|_, _| None);
        // the ground the game reads along the track
        let mut worst = (0.0_f64, 0.0_f64);
        for step in 0..=30 {
            let x = 110.0 + 2.0 * f64::from(step);
            let d =
                (dry.heightmap.sample_game(x, 129.0) - wet.heightmap.sample_game(x, 129.0)).abs();
            if d > worst.0 {
                worst = (d, x);
            }
        }
        // and the vertices of the cells its bed crosses, along the river, which the solve may still move by the rows of the
        // held vertices beside them (a centimetre on this hillside; the corner held at its ground moved the track by 0.46 m)
        let mut corners = (0.0_f64, 0.0_f64, 0.0_f64);
        for (k, x, y) in cells() {
            if (124.0..=132.0).contains(&y) && (130.0..=150.0).contains(&x) {
                let d = f64::from((dry.heightmap.h[k] - wet.heightmap.h[k]).abs());
                if d > corners.0 {
                    corners = (d, x, y);
                }
            }
        }
        assert!(
            worst.0 <= 0.01 && corners.0 <= 0.05,
            "the ground under the track differs by {:.3} m at x = {} beside a river bed, a vertex of its cells by {:.3} m at ({}, {})",
            worst.0,
            worst.1,
            corners.0,
            corners.1,
            corners.2
        );
    }

    #[test]
    fn the_hands_ground_under_a_track_is_still_held() {
        // only the water's beds are let go of: a vertex the hand shaped is the user's whatever lies on it
        let base = hillside(64);
        let held = river_under_the_track();
        let net = both();
        let strips = strips_of(&net, &base);
        let solved = solve_wet(&base, &net, &strips, &held, &[], &|_, _| None);
        for (k, x, y) in cells() {
            if (y - 128.0).abs() <= 8.0 && (130.0..=150.0).contains(&x) {
                assert!(
                    (solved.heightmap.h[k] - base.h[k]).abs() <= 1e-6,
                    "the hand's vertex at ({x}, {y}) moved"
                );
            }
        }
    }

    #[test]
    fn a_road_over_a_bed_the_water_holds_reports_what_it_wants_there() {
        // the road is held by the bed, so the solve cannot move it: it says which heights the lines want over the beds,
        // for the build to compare with the ground the water dug (review finding N3, second half)
        let base = hillside(64);
        let held = river_under_the_track();
        let net = both();
        let strips = strips_of(&net, &base);
        let solved = solve_wet(&base, &net, &strips, &held, &held, &|_, _| None);
        let roads: Vec<_> = solved.held_footprint.iter().filter(|p| !p.rail).collect();
        let rails: Vec<_> = solved.held_footprint.iter().filter(|p| p.rail).collect();
        assert!(
            !roads.is_empty() && !rails.is_empty(),
            "{roads:?} {rails:?}"
        );
        let wanted = stretch_height_at(&net, &strips, "road/1", (140.0, 137.0)).unwrap();
        let (col, row) = (35_usize, 34_usize);
        let at = roads
            .iter()
            .find(|p| p.vertex == row * 64 + col)
            .expect("the road's vertex over the bed");
        assert!((at.height - wanted).abs() <= 0.5, "{at:?} against {wanted}");
        let rail = rails
            .iter()
            .find(|p| p.vertex == 32 * 64 + 35)
            .expect("the track's vertex over the bed");
        assert!(
            (rail.height - f64::from(solved.heightmap.h[32 * 64 + 35])).abs() <= 1e-9,
            "{rail:?}"
        );
        assert!(solved.rail_beds.binary_search(&(32 * 64 + 35)).is_ok());
        let sorted = solved
            .held_footprint
            .windows(2)
            .all(|w| (w[0].vertex, w[0].rail) < (w[1].vertex, w[1].rail));
        assert!(sorted, "not sorted by vertex");
    }
}
