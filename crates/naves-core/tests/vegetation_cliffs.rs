// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Soil does not stay on cliffs (mountain forest design 4).

#![expect(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    reason = "test code and helpers; failing loudly is the point, the numbers are tiny"
)]

use naves_core::heightmap::Heightmap;
use naves_core::surface::{SurfaceClass, SurfaceGrid};
use naves_core::vegetation::cliffs::paint_cliffs;

const SOIL: [SurfaceClass; 5] = [
    SurfaceClass::Grass,
    SurfaceClass::Meadow,
    SurfaceClass::Scrub,
    SurfaceClass::ForestConifer,
    SurfaceClass::ForestDeciduous,
];

/// 256 m of ground with the height `height(x)` metres east of the west edge.
fn ground(height: impl Fn(f64) -> f64) -> Heightmap {
    Heightmap {
        size: 64,
        cell_m: 4.0,
        h: (0..64 * 64)
            .map(|i| height(f64::from(i % 64) * 4.0) as f32)
            .collect(),
    }
}

fn plane(deg: f64) -> Heightmap {
    ground(move |x| x * deg.to_radians().tan())
}

/// Ground of one class in cells of 1 m.
fn only(class: SurfaceClass) -> SurfaceGrid {
    SurfaceGrid::from_fn(256, 1.0, |_, _| class)
}

/// The cells of rock, without those near the edge of the map, where the ground ends.
fn rock(grid: &SurfaceGrid) -> Vec<(u32, u32)> {
    let cells = (16..240).flat_map(|row| (16..240).map(move |col| (col, row)));
    cells
        .filter(|&(col, row)| {
            let index = grid.cell_index(col, row).unwrap();
            grid.class_of(index) == Some(SurfaceClass::Rock)
        })
        .collect()
}

const CELLS: usize = 224 * 224;

#[test]
fn soil_on_a_cliff_turns_to_rock() {
    for class in SOIL {
        let rock_at = |deg: f64| {
            let mut grid = only(class);
            let changed = paint_cliffs(&mut grid, &plane(deg), 7);
            let rock = rock(&grid).len();
            assert!(changed >= rock);
            rock
        };
        assert_eq!(rock_at(39.0), 0, "{class:?}");
        assert_eq!(rock_at(51.0), CELLS, "{class:?}");
        // between the two some of it, more on steeper ground
        let (less, more) = (rock_at(43.0), rock_at(47.0));
        assert!(less > CELLS / 50, "{class:?}: {less}");
        assert!(more > less && more < CELLS * 49 / 50, "{class:?}: {more}");
    }
}

#[test]
fn the_limit_wanders_from_place_to_place() {
    let mut grid = only(SurfaceClass::ForestConifer);
    paint_cliffs(&mut grid, &plane(45.0), 7);
    let rock = rock(&grid);
    // patches, not single cells: most cells of rock have rock beside them
    let beside = rock
        .iter()
        .filter(|&&(col, row)| {
            grid.class_of(grid.cell_index(col + 1, row).unwrap()) == Some(SurfaceClass::Rock)
        })
        .count();
    assert!(beside * 10 > rock.len() * 8, "{beside} of {}", rock.len());
    // and another seed has others
    let mut other = only(SurfaceClass::ForestConifer);
    paint_cliffs(&mut other, &plane(45.0), 8);
    assert_ne!(other, grid);
}

#[test]
fn other_ground_and_painted_cells_stay() {
    for class in SurfaceClass::ALL.into_iter().filter(|c| !SOIL.contains(c)) {
        let mut grid = only(class);
        assert_eq!(paint_cliffs(&mut grid, &plane(70.0), 7), 0, "{class:?}");
        assert!(grid == only(class), "{class:?}");
    }
    let mut grid = only(SurfaceClass::Meadow);
    let painted = grid.cell_index(100, 100).unwrap();
    grid.mark_edited(painted);
    paint_cliffs(&mut grid, &plane(70.0), 7);
    assert_eq!(grid.class_of(painted), Some(SurfaceClass::Meadow));
    assert_eq!(rock(&grid).len(), CELLS - 1);
}

#[test]
fn every_cliff_of_a_rough_ground_is_found() {
    let hills = |x: f64, y: f64| {
        60.0 * (x / 23.0).sin() * (y / 31.0).cos() + 9.0 * (x / 5.0).sin() + 7.0 * (y / 4.0).cos()
    };
    let hm = Heightmap {
        size: 64,
        cell_m: 4.0,
        h: (0..64 * 64)
            .map(|i| hills(f64::from(i % 64) * 4.0, f64::from(i / 64) * 4.0) as f32)
            .collect(),
    };
    let mut grid = only(SurfaceClass::Grass);
    paint_cliffs(&mut grid, &hm, 7);
    let (mut gentle, mut steep) = (0, 0);
    for (row, col) in (0..256).flat_map(|row| (0..256).map(move |col| (row, col))) {
        let (x, y) = (f64::from(col) + 0.5, f64::from(row) + 0.5);
        let height = |dx: f64, dy: f64| f64::from(hm.sample(x + dx, y + dy).height);
        let east = (height(6.0, 0.0) - height(-6.0, 0.0)) / 12.0;
        let north = (height(0.0, 6.0) - height(0.0, -6.0)) / 12.0;
        let slope = east.hypot(north).atan().to_degrees();
        let rock = grid.at(x, y) == SurfaceClass::Rock;
        if slope < 40.0 {
            assert!(!rock, "rock at {x} {y}: {slope}");
            gentle += 1;
        } else if slope > 50.0 {
            assert!(rock, "no rock at {x} {y}: {slope}");
            steep += 1;
        }
    }
    assert!(gentle > 1000 && steep > 1000, "{gentle} {steep}");
}

#[test]
fn a_low_bank_is_no_cliff() {
    // 3 m high and as steep as the heightmap has it, and a wall of 30 m
    let bank = |height: f64| {
        let mut grid = only(SurfaceClass::Grass);
        paint_cliffs(
            &mut grid,
            &ground(move |x| if x < 128.0 { 0.0 } else { height }),
            7,
        );
        rock(&grid).len()
    };
    assert_eq!(bank(3.0), 0);
    assert!(bank(30.0) > 224 * 4);
}

#[test]
fn the_rock_is_the_same_with_any_number_of_threads() {
    let with = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
        pool.build().unwrap().install(|| {
            let mut grid = only(SurfaceClass::Grass);
            paint_cliffs(&mut grid, &plane(45.0), 7);
            grid
        })
    };
    assert_eq!(with(1), with(5));
}
