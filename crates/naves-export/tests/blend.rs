// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The class mix of a mask pixel: the soft band at a border between two ground classes.

use naves_core::surface::{SurfaceClass, SurfaceGrid};
use naves_export::blend::{BorderDistance, ClassMix, border_distance, class_mix};

/// Side of a mask pixel in metres in these tests.
const PX_M: f64 = 0.5;

/// The map position of the centre of mask pixel column `gx`.
#[expect(
    clippy::cast_precision_loss,
    reason = "test coordinates are far below 2^53"
)]
fn x_of(gx: i64) -> f64 {
    (gx as f64 + 0.5) * PX_M
}

/// The map position of the centre of mask row `gy`, which counts from the north.
#[expect(
    clippy::cast_precision_loss,
    reason = "test coordinates are far below 2^53"
)]
fn y_of(gy: i64, map_size_m: f64) -> f64 {
    map_size_m - (gy as f64 + 0.5) * PX_M
}

/// The mix of the mask pixel (`gx`, `gy`).
fn mix(grid: &SurfaceGrid, border: &BorderDistance, gx: i64, gy: i64, map_size_m: f64) -> ClassMix {
    class_mix(grid, border, gx, gy, PX_M, map_size_m)
}

/// The share of `class` in `mix`; 0 for a class the mix does not have.
fn share(mix: ClassMix, class: SurfaceClass) -> f64 {
    let slot = SurfaceClass::ALL
        .iter()
        .position(|known| *known == class)
        .unwrap_or(0);
    match mix {
        ClassMix::One(one) => {
            if one == class {
                1.0
            } else {
                0.0
            }
        }
        ClassMix::Mixed(weights) => weights.get(slot).copied().unwrap_or(0.0),
    }
}

/// A grid of `size` cells of 1 m with grass west of x = 100 m and soil east of it, every cell soft.
fn two_classes(size: u32) -> SurfaceGrid {
    SurfaceGrid::from_fn(size, 1.0, |col, _| {
        if col < 100 {
            SurfaceClass::Grass
        } else {
            SurfaceClass::Soil
        }
    })
}

#[test]
fn far_from_border_is_own_class() {
    let mut grid = two_classes(200);
    grid.fill_edge(32); // 4 m
    let border = border_distance(&grid);
    assert_eq!(
        mix(&grid, &border, 100, 20, 200.0),
        ClassMix::One(SurfaceClass::Grass),
        "x = 50 m, 50 m west of the border"
    );
    assert_eq!(
        mix(&grid, &border, 300, 20, 200.0),
        ClassMix::One(SurfaceClass::Soil),
        "x = 150 m, 50 m east of the border"
    );
}

#[test]
fn hard_cell_keeps_own_class() {
    // `from_fn` gives every cell edge 0: the border is hard on both of its sides
    let grid = two_classes(200);
    let border = border_distance(&grid);
    assert_eq!(
        mix(&grid, &border, 199, 20, 200.0),
        ClassMix::One(SurfaceClass::Grass),
        "x = 99.75 m, the grass cell beside the border"
    );
    assert_eq!(
        mix(&grid, &border, 200, 20, 200.0),
        ClassMix::One(SurfaceClass::Soil),
        "x = 100.25 m, the soil cell beside the border"
    );
}

#[test]
fn band_has_the_edge_width() {
    let mut grid = two_classes(200);
    grid.fill_edge(32); // 4 m
    let border = border_distance(&grid);
    let map_size_m = 200.0;
    for gx in 0..400_i64 {
        let x = x_of(gx);
        let own = if x < 100.0 {
            SurfaceClass::Grass
        } else {
            SurfaceClass::Soil
        };
        for gy in 20..84_i64 {
            let got = mix(&grid, &border, gx, gy, map_size_m);
            if (x - 100.0).abs() > 3.5 {
                assert_eq!(got, ClassMix::One(own), "x = {x} m, row {gy}");
            }
            let y = y_of(gy, map_size_m);
            assert_eq!(grid.at(x, y), own, "the grid is what the test expects");
        }
    }
    // the two pixel columns nearest the border hold both classes, on average over 64 rows
    for (gx, other) in [(199_i64, SurfaceClass::Soil), (200, SurfaceClass::Grass)] {
        let average: f64 = (20..84_i64)
            .map(|gy| share(mix(&grid, &border, gx, gy, map_size_m), other))
            .sum::<f64>()
            / 64.0;
        assert!(
            (0.2..0.8).contains(&average),
            "column {gx} at x = {} m: {average} of {other:?}",
            x_of(gx)
        );
    }
    // and the band sits on the border: the disc's 2 m radius carried by the noise reach about 1.75 m from it, the
    // noise and the 1/255 floor cutting its edge, so a metre either side of the border always mixes
    for gx in 0..400_i64 {
        let x = x_of(gx);
        if (x - 100.0).abs() > 1.0 {
            continue;
        }
        let mixed = (20..84_i64)
            .map(|gy| mix(&grid, &border, gx, gy, map_size_m))
            .any(|got| matches!(got, ClassMix::Mixed(_)));
        assert!(mixed, "x = {x} m is inside the band but stays hard");
    }
}

#[test]
fn mixed_weights_sum_to_one() {
    let mut grid = two_classes(200);
    grid.fill_edge(32);
    let border = border_distance(&grid);
    let mut mixed_cells = 0_usize;
    for gx in 190..210_i64 {
        for gy in 20..84_i64 {
            if let ClassMix::Mixed(weights) = mix(&grid, &border, gx, gy, 200.0) {
                mixed_cells += 1;
                let sum: f64 = weights.iter().sum();
                assert!((sum - 1.0).abs() < 1e-9, "x = {} m: {sum}", x_of(gx));
                for weight in weights {
                    assert!((0.0..=1.0).contains(&weight), "share {weight} of one pixel");
                }
            }
        }
    }
    assert!(mixed_cells > 0, "the border has no mixed pixel at all");
}

#[test]
fn same_pixel_same_mix() {
    let mut grid = two_classes(200);
    grid.fill_edge(32);
    let border = border_distance(&grid);
    for gx in 195..205_i64 {
        for gy in 20..24_i64 {
            let got = mix(&grid, &border, gx, gy, 200.0);
            assert_eq!(got, mix(&grid, &border, gx, gy, 200.0), "twice the same");
            // the same grid, built again: the mix comes from the coordinate, not from state
            let mut again = two_classes(200);
            again.fill_edge(32);
            assert_eq!(got, mix(&again, &border_distance(&again), gx, gy, 200.0));
        }
    }
}

#[test]
fn fast_path_agrees_with_full_path() {
    // A 1 m field of soil east of a grass border at x = 100 m, every cell soft at 2 m: a disc of 1 m around a pixel
    // in the cell at column 130 reaches 1.75 m at most, and the nearest grass is 31 m away, so the shortcut answers.
    let grid_at = |island: bool| {
        let mut grid = SurfaceGrid::from_fn(200, 1.0, |col, row| {
            if island && (col, row) == (128, 20) {
                SurfaceClass::Rock
            } else if col < 100 {
                SurfaceClass::Grass
            } else {
                SurfaceClass::Soil
            }
        });
        grid.fill_edge(16); // 2 m
        grid
    };
    // the pixel at x = 130.75 m, y = 20.25 m: column 130, row 20
    let (gx, gy) = (261, 359);
    let plain = grid_at(false);
    let border = border_distance(&plain);
    assert!(
        f64::from(border.cells(plain.cell_index(130, 20).unwrap_or(0))) > 2.5,
        "the pixel is far enough from the border for the shortcut"
    );
    let shortcut = mix(&plain, &border, gx, gy, 200.0);

    // a rock cell two cells west of it: the shortcut no longer fires, the disc is sampled, and the island is 1.75 m
    // away, out of its reach
    let with_island = grid_at(true);
    let border = border_distance(&with_island);
    assert!(
        f64::from(border.cells(with_island.cell_index(130, 20).unwrap_or(0))) <= 2.5,
        "the island is close enough to switch the shortcut off"
    );
    let full = mix(&with_island, &border, gx, gy, 200.0);
    assert_eq!(full, ClassMix::One(SurfaceClass::Soil), "the full path");
    assert_eq!(shortcut, full, "the shortcut agrees with the full path");

    // and the island is in reach one cell nearer: the control that the full path really mixes
    let near = mix(&with_island, &border, 259, 359, 200.0); // x = 129.75 m, column 129
    assert!(
        matches!(near, ClassMix::Mixed(_)),
        "the island shows one cell west: {near:?}"
    );
}

#[test]
fn border_distance_counts_cells() {
    let grid = SurfaceGrid::from_fn(32, 1.0, |col, row| {
        if (col, row) == (10, 10) {
            SurfaceClass::Rock
        } else {
            SurfaceClass::Grass
        }
    });
    let border = border_distance(&grid);
    let at = |col: u32, row: u32| {
        grid.cell_index(col, row)
            .map_or(0, |index| border.cells(index))
    };
    assert_eq!(at(10, 10), 1, "the island's own cell");
    assert_eq!(at(11, 10), 1, "the neighbour");
    assert_eq!(at(10, 11), 1, "the neighbour north of it");
    assert_eq!(at(13, 10), 3, "three cells away");
    assert_eq!(at(10, 13), 3, "three cells north");
    assert_eq!(at(13, 13), 3, "the distance is Chebyshev");
    assert_eq!(at(14, 10), 4, "four cells away");
    // nothing of another class anywhere: the distance saturates
    let uniform = SurfaceGrid::from_fn(32, 1.0, |_, _| SurfaceClass::Grass);
    assert_eq!(border_distance(&uniform).cells(0), 255);
    assert_eq!(
        border_distance(&grid).cells(usize::MAX),
        255,
        "off the grid"
    );
}
