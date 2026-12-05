// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corridor of the grid height solve: which vertices of a road's surroundings are unknowns.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; a helper whose map or size does not fit must fail loudly"
)]

use std::collections::{BTreeMap, BTreeSet};

use naves_core::gridsolve::{GridSolveError, corridor, corridor_limited};
use naves_core::heightmap::Heightmap;
use naves_core::profile::RoadStrip;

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
