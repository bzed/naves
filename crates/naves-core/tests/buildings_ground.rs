// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The height of a building and the ground under it (design 6.8).

#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

use naves_core::buildings::{
    BuildingId, BuildingModel, Category, Entrance, EntranceKind, Ground, GroundFault,
    MOVE_MAX_LANDMARK_M, MOVE_MAX_M, NoHeight, Placed, PlacedBuilding, ROAD_HOLD_M, SEA_M, SLOPE,
    SLOPE_REACH_M, Seat, Shape, Style, check, held_ground, move_max_m, pads_moved,
};
use naves_core::flat::{Point, Rect, hull, segment_distance};
use naves_core::heightmap::Heightmap;
use naves_core::surround::{KeepKind, Outline, Surroundings};

#[path = "common/buildings.rs"]
mod buildings;

use buildings::{SIDE_M, kept, terrain};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, RngSeed};

/// The cell sizes of the example map and of large ones.
const CELLS: [f32; 2] = [4.0, 16.0];
fn free(hm: &Heightmap) -> Vec<bool> {
    vec![false; hm.h.len()]
}

/// The flags of the vertices for which `is` holds.
fn fixed_where(hm: &Heightmap, is: impl Fn(f64, f64) -> bool) -> Vec<bool> {
    let c = f64::from(hm.cell_m);
    (0..hm.h.len())
        .map(|i| {
            let size = hm.size as usize;
            let (col, row) = (i % size, i / size);
            is(
                f64::from(u32::try_from(col).unwrap()) * c,
                f64::from(u32::try_from(row).unwrap()) * c,
            )
        })
        .collect()
}

/// The middle of a cell near the middle of the map, so that a house is not centred on a vertex at any cell size.
fn middle(cell: f32) -> Point {
    let c = f64::from(cell);
    (128.0 + c / 2.0, 128.0 + c / 2.0)
}

fn door(at: Point, dir: Point, sill: f64, stairs: bool) -> Entrance {
    Entrance {
        at,
        dir,
        width: 1.2,
        sill,
        stairs,
        kind: EntranceKind::Door,
    }
}

/// A door in the middle of the south wall of a house of 10 x 8 m.
fn south(sill: f64) -> Entrance {
    door((0.0, -4.0), (0.0, -1.0), sill, false)
}

/// A house of `width` x `deep` m around the model's zero, x along.
fn model(
    category: Category,
    (width, deep): (f64, f64),
    floor: Option<f64>,
    depth: f64,
    entrances: Vec<Entrance>,
) -> BuildingModel {
    let (a, b) = (width / 2.0, deep / 2.0);
    BuildingModel {
        path: "h.p3d".to_string(),
        shape: Shape {
            rect: Rect {
                centre: (0.0, 0.0),
                along: (1.0, 0.0),
                half: (a, b),
            },
            outline: vec![(-a, -b), (a, -b), (a, b), (-a, b)],
            height: 6.0,
            depth,
            floor,
            entrances,
            enterable: true,
        },
        category,
        style: Style::Any,
        weight: 1.0,
        storeys: 1,
        palace: None,
        set: None,
        places: Vec::new(),
        climate: None,
        purpose: None,
        usage: Vec::new(),
        loot: false,
        archive: "a.pbo".to_string(),
    }
}

fn house(floor: f64, entrances: Vec<Entrance>) -> BuildingModel {
    model(Category::House, (10.0, 8.0), Some(floor), 1.8, entrances)
}

fn put(model: &BuildingModel, at: Point) -> [Placed<'_>; 1] {
    [Placed {
        model,
        at,
        yaw: 0.0,
    }]
}

/// The lowest and highest ground of the rectangle from `from` to `to`, sampled finely.
fn ground(hm: &Heightmap, from: Point, to: Point) -> (f64, f64) {
    let mut found = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..=80 {
        for j in 0..=80 {
            let x = from.0 + (to.0 - from.0) * f64::from(i) / 80.0;
            let y = from.1 + (to.1 - from.1) * f64::from(j) / 80.0;
            let h = hm.sample_game(x, y);
            found = (found.0.min(h), found.1.max(h));
        }
    }
    found
}

/// The ground of a house of 10 x 8 m at `at`.
fn under(hm: &Heightmap, at: Point) -> (f64, f64) {
    ground(hm, (at.0 - 5.0, at.1 - 4.0), (at.0 + 5.0, at.1 + 4.0))
}

/// The lowest ground in the 2 m in front of the south door.
fn before_the_door(hm: &Heightmap, at: Point) -> f64 {
    ground(hm, (at.0 - 0.6, at.1 - 6.0), (at.0 + 0.6, at.1 - 4.0)).0
}

/// Seats the house, takes it and gives the seat and the finished terrain.
fn build(hm: &Heightmap, parts: &[Placed], max_move: f64) -> Result<(Seat, Heightmap), NoHeight> {
    let mut all = Ground::new(hm, &free(hm));
    let seat = all.seat(parts, max_move)?;
    all.take(&seat);
    Ok((seat, all.finish().0))
}

/// A flat map of the example, its ground at 100 m.
fn flat() -> Heightmap {
    terrain(SIDE_M, 4.0, |_, _| 100.0)
}

/// A house of 10 m by 6 m around `at`, standing at 100 m.
fn placed_at(id: BuildingId, slot: u32, at: Point) -> PlacedBuilding {
    let (x, y) = at;
    PlacedBuilding {
        id,
        slot,
        model: "house.p3d".to_string(),
        at,
        yaw: 0.0,
        zero_m: 100.0,
        moved_m: 0.0,
        gap_m: 0.0,
        step_m: 0.0,
        by_user: false,
        outline: vec![
            (x - 5.0, y - 3.0),
            (x + 5.0, y - 3.0),
            (x + 5.0, y + 3.0),
            (x - 5.0, y + 3.0),
        ],
        fronts: Vec::new(),
        height_m: 6.0,
    }
}

/// The terrain with the ground at `at` raised by `by`, and nothing else changed.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "small whole numbers"
)]
fn raised(hm: &Heightmap, at: Point, by: f64) -> Heightmap {
    let mut after = hm.clone();
    let c = f64::from(hm.cell_m);
    let size = hm.size as usize;
    let col = (at.0 / c).round() as usize;
    let row = (at.1 / c).round() as usize;
    if let Some(vertex) = after.h.get_mut(row * size + col) {
        *vertex += by as f32;
    }
    after
}

#[test]
fn the_ground_moved_under_each_building_is_read_once() {
    // a flat map, a house whose ground was raised by 2 m and a palace of two parts moved by 1 m and by 3 m
    let before = flat();
    let house = raised(&before, (64.0, 64.0), 2.0);
    let court = raised(&house, (128.0, 128.0), 1.0);
    let after = raised(&court, (160.0, 128.0), 3.0);
    let buildings = vec![
        placed_at(BuildingId::Way(7), 0, (64.0, 64.0)),
        placed_at(BuildingId::Way(8), 0, (128.0, 128.0)),
        placed_at(BuildingId::Way(8), 1, (160.0, 128.0)),
    ];
    let moved = pads_moved(&before, &after, &buildings);
    // one reading a building, a palace with the worst of its parts
    assert_eq!(
        moved.keys().copied().collect::<Vec<_>>(),
        [BuildingId::Way(7), BuildingId::Way(8)]
    );
    assert!((moved[&BuildingId::Way(7)] - 2.0).abs() < 1e-6, "{moved:?}");
    // the palace's first part was moved by 1 m and its second by 3 m: the worst of them is told
    assert!(
        (moved[&BuildingId::Way(8)] - 3.0).abs() < 1e-6,
        "the worst of the parts of a palace: {moved:?}"
    );
}

#[test]
fn a_building_whose_pad_is_off_the_grid_moved_nothing() {
    // the terrain before and after are of different sizes: no reading, and no building in the map
    let before = flat();
    let after = raised(&before, (64.0, 64.0), 2.0);
    let other = naves_core::heightmap::Heightmap {
        size: 3,
        cell_m: 4.0,
        h: vec![100.0; 9],
    };
    let buildings = vec![placed_at(BuildingId::Way(7), 0, (64.0, 64.0))];
    assert!(pads_moved(&other, &after, &buildings).is_empty());
}

#[test]
fn the_limits_of_the_ground_follow_the_building() {
    assert!((move_max_m(false, false) - MOVE_MAX_M).abs() < f64::EPSILON);
    assert!((move_max_m(true, false) - MOVE_MAX_LANDMARK_M).abs() < f64::EPSILON);
    assert!((move_max_m(false, true) - MOVE_MAX_LANDMARK_M).abs() < f64::EPSILON);
}

#[test]
fn flat_ground_stays() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |_, _| 10.0);
        let m = house(0.5, vec![south(0.4)]);
        let mut all = Ground::new(&hm, &free(&hm));
        let seat = all.seat(&put(&m, middle(cell)), MOVE_MAX_M).unwrap();
        assert!((seat.zero_m - 10.0).abs() < 1e-6, "{}", seat.zero_m);
        assert!(!seat.shaped);
        assert!((seat.step_m - 0.4).abs() < 1e-6, "{}", seat.step_m);
        all.take(&seat);
        let (after, earth) = all.finish();
        assert_eq!(after, hm);
        assert_eq!(
            (earth.pads, earth.cut_m3, earth.fill_m3, earth.worst_m),
            (0, 0.0, 0.0, 0.0)
        );
        assert_eq!(check(&after, &put(&m, middle(cell)), seat.zero_m), None);
    }
}

/// A beach that rises by 5 % to the north: the sea reaches as far as [`SEA_M`].
#[test]
fn a_house_stands_only_where_the_sea_does_not_reach() {
    for cell in CELLS {
        let hm = terrain(SIDE_M, cell, |_, y| (0.05 * (y - 64.0)).max(0.0));
        let m = house(0.5, vec![south(0.2)]);
        let shore = 64.0 + SEA_M / 0.05;
        // the south wall, 4 m before the middle, is the lowest
        for (at, stands) in [
            ((130.0, 30.0), false),
            ((130.0, shore), false),
            ((130.0, shore + 3.5), false),
            ((130.0, shore + 4.5), true),
            ((130.0, 200.0), true),
        ] {
            let ground = Ground::new(&hm, &free(&hm));
            let seat = ground.seat(&put(&m, at), MOVE_MAX_M);
            assert_eq!(seat.is_ok(), stands, "{at:?} {seat:?}");
            // what the user puts there stands, on a beach or in the sea, and as it would on dry land
            let users = ground.seat_anyway(&put(&m, at));
            assert!((users.zero_m - under(&hm, at).0).abs() < 1.0, "{users:?}");
            assert!(users.step_m <= 0.4 + 1e-4, "{users:?}");
        }
    }
}

#[test]
fn a_gentle_slope_stays_and_the_foundation_covers_it() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |x, _| 0.05 * x);
        let m = house(0.6, Vec::new());
        let at = middle(cell);
        let (seat, after) = build(&hm, &put(&m, at), MOVE_MAX_M).unwrap();
        assert!(!seat.shaped);
        assert_eq!(after, hm);
        let (low, high) = under(&after, at);
        assert!(high - seat.zero_m <= 0.3 + 1e-4);
        assert!(seat.zero_m - low <= 1.6 + 1e-4);
    }
}

/// The steepest rise per metre between neighbouring vertices of `after`, but not more than it was in `before`.
fn steeper_than_the_limit(before: &Heightmap, after: &Heightmap) -> f64 {
    let size = before.size;
    let mut worst: f64 = 0.0;
    for row in 0..size {
        for col in 0..size {
            for (dc, dr) in [(1u32, 0u32), (0, 1)] {
                if col + dc >= size || row + dr >= size {
                    continue;
                }
                let rise = |hm: &Heightmap| {
                    f64::from((hm.at(col, row) - hm.at(col + dc, row + dr)).abs())
                        / f64::from(hm.cell_m)
                };
                let now = rise(after);
                if now > rise(before) + 1e-5 {
                    worst = worst.max(now - SLOPE);
                }
            }
        }
    }
    worst
}

#[test]
fn a_steep_slope_gets_a_pad_within_the_slope_limit() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |x, _| 0.22 * x);
        let m = house(0.6, Vec::new());
        let at = middle(cell);
        let mut all = Ground::new(&hm, &free(&hm));
        let seat = all.seat(&put(&m, at), MOVE_MAX_M).unwrap();
        assert!(seat.shaped, "{cell}");
        all.take(&seat);
        let (after, earth) = all.finish();
        assert_eq!(check(&after, &put(&m, at), seat.zero_m), None, "{cell}");
        let (low, high) = under(&after, at);
        assert!(high - seat.zero_m <= 0.3 + 1e-4);
        assert!(seat.zero_m - low <= 1.6 + 1e-4);
        assert!(steeper_than_the_limit(&hm, &after) <= 1e-4);
        assert_eq!(earth.pads, 1);
        assert!(earth.cut_m3 > 0.0 && earth.fill_m3 >= 0.0);
        assert!(earth.worst_m > 0.0 && earth.worst_m <= MOVE_MAX_M + 1e-4);
    }
}

/// A street of 7 m along x at y = 0, the ground rising along it; the house 4 m from its edge, door to the street.
fn beside_the_street(cell: f32, grade: f64) -> Result<Seat, NoHeight> {
    let hm = buildings::terrain(SIDE_M, cell, |x, _| grade * x);
    let fixed = fixed_where(&hm, |_, y| y <= 3.5 + 1.5 * f64::from(cell));
    let m = house(0.5, vec![south(0.2)]);
    let at = (128.0 + f64::from(cell) / 2.0, 3.5 + 4.0 + 4.0);
    Ground::new(&hm, &fixed).seat(&put(&m, at), MOVE_MAX_M)
}

#[test]
fn a_house_beside_a_street_that_climbs_8_percent_stands() {
    for cell in CELLS {
        let seat = beside_the_street(cell, 0.08).unwrap();
        assert!(seat.step_m <= 0.4 + 1e-4, "{cell} {}", seat.step_m);
    }
}

#[test]
fn at_15_percent_it_has_no_height() {
    for cell in CELLS {
        assert_eq!(
            beside_the_street(cell, 0.15).err(),
            Some(NoHeight::Fixed),
            "{cell}"
        );
    }
}

#[test]
fn no_fixed_vertex_moves() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |x, y| {
            10.0 + 3.0 * (x / 17.0).sin() + 2.0 * (y / 11.0).cos()
        });
        let fixed = fixed_where(&hm, |x, y| {
            (x - 128.0).abs() < 10.0 || (y - 100.0).abs() < 8.0
        });
        let m = house(0.5, vec![south(0.2)]);
        let mut all = Ground::new(&hm, &fixed);
        let mut taken = 0;
        for i in 0..8 {
            for j in 0..8 {
                let at = (40.0 + 25.0 * f64::from(i), 40.0 + 25.0 * f64::from(j));
                if let Ok(seat) = all.seat(&put(&m, at), MOVE_MAX_LANDMARK_M) {
                    all.take(&seat);
                    taken += 1;
                }
            }
        }
        assert!(taken > 5, "{cell} {taken}");
        let (after, _) = all.finish();
        for ((before, after), fixed) in hm.h.iter().zip(&after.h).zip(&fixed) {
            if *fixed {
                assert_eq!(before.to_bits(), after.to_bits());
            }
        }
    }
}

/// A house over a step in the ground: held at 100 m to the south, free and 5 m higher to the north.
fn over_a_step(cell: f32, max_move: f64) -> Result<(Seat, Heightmap, Heightmap), NoHeight> {
    let step = 128.0;
    let hm = buildings::terrain(SIDE_M, cell, |_, y| if y <= step { 100.0 } else { 105.0 });
    let fixed = fixed_where(&hm, |_, y| y <= step);
    let m = house(0.6, Vec::new());
    let mut all = Ground::new(&hm, &fixed);
    let seat = all.seat(&put(&m, middle(cell)), max_move)?;
    all.take(&seat);
    let (after, _) = all.finish();
    assert_eq!(check(&after, &put(&m, middle(cell)), seat.zero_m), None);
    Ok((seat, after, hm))
}

#[test]
fn a_cut_of_3_m_is_refused_and_allowed_for_a_landmark() {
    for cell in CELLS {
        assert_eq!(
            over_a_step(cell, MOVE_MAX_M).err(),
            Some(NoHeight::TooMuchEarth),
            "{cell}"
        );
        let (seat, after, before) = over_a_step(cell, MOVE_MAX_LANDMARK_M).unwrap();
        assert!(seat.shaped);
        let cut = before
            .h
            .iter()
            .zip(&after.h)
            .map(|(b, a)| b - a)
            .fold(0.0_f32, f32::max);
        assert!(cut > 3.0 && cut <= 4.0, "{cell} {cut}");
    }
}

/// A slope rising to the north, so that the ground before the south door is the lowest.
fn door_downhill(cell: f32, stairs: bool) -> (Seat, Heightmap) {
    let hm = buildings::terrain(SIDE_M, cell, |_, y| 0.12 * y);
    let mut entrance = south(0.4);
    entrance.stairs = stairs;
    let m = house(0.6, vec![entrance]);
    build(&hm, &put(&m, middle(cell)), MOVE_MAX_M).unwrap()
}

#[test]
fn the_step_at_a_door_is_at_most_0_4_m() {
    for cell in CELLS {
        let (seat, after) = door_downhill(cell, false);
        let step = seat.zero_m + 0.4 - before_the_door(&after, middle(cell));
        assert!(step <= 0.4 + 1e-3, "{cell} {step}");
        assert!(seat.step_m <= 0.4 + 1e-3);
        assert!(seat.shaped, "{cell}");
    }
}

#[test]
fn stairs_allow_more() {
    for cell in CELLS {
        let (with, after) = door_downhill(cell, true);
        let (without, _) = door_downhill(cell, false);
        assert!(!with.shaped, "{cell}");
        assert!(with.zero_m > without.zero_m + 0.05, "{cell}");
        assert_eq!(with.step_m, 0.0);
        assert!(with.zero_m + 0.4 - before_the_door(&after, middle(cell)) > 0.4);
    }
}

#[test]
fn a_door_on_an_upper_floor_does_not_count() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |_, y| 0.12 * y);
        let upper = house(0.6, vec![south(3.0)]);
        let none = house(0.6, Vec::new());
        let at = middle(cell);
        let a = build(&hm, &put(&upper, at), MOVE_MAX_M).unwrap().0;
        let b = build(&hm, &put(&none, at), MOVE_MAX_M).unwrap().0;
        assert!((a.zero_m - b.zero_m).abs() < 1e-9);
        assert_eq!((a.shaped, a.step_m), (b.shaped, 0.0));
    }
}

#[test]
fn a_house_without_a_known_floor_uses_its_lowest_sill() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |_, _| 10.0);
        let mut m = house(
            0.0,
            vec![south(0.5), door((0.0, 4.0), (0.0, 1.0), 0.1, false)],
        );
        m.shape.floor = None;
        let (seat, _) = build(&hm, &put(&m, middle(cell)), MOVE_MAX_M).unwrap();
        // 0.1 m sill: the ground 0.2 m under it
        assert!((seat.zero_m - 10.1).abs() < 1e-5, "{}", seat.zero_m);
    }
}

#[test]
fn a_low_floor_wins_over_a_high_sill() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |_, _| 10.0);
        let m = house(0.1, vec![south(1.0)]);
        let (seat, after) = build(&hm, &put(&m, middle(cell)), MOVE_MAX_M).unwrap();
        assert!(!seat.shaped);
        assert_eq!(after, hm);
        assert!(under(&after, middle(cell)).1 <= seat.zero_m + 0.1 - 0.2 + 1e-5);
        assert!(seat.step_m > 0.4, "{}", seat.step_m);
    }
}

#[test]
fn two_neighbours_on_a_slope_share_the_ground_between_them() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |x, _| 0.22 * x);
        let m = house(0.6, Vec::new());
        let (a, b) = (middle(cell), (middle(cell).0 + 12.0, middle(cell).1));
        let mut all = Ground::new(&hm, &free(&hm));
        let first = all.seat(&put(&m, a), 10.0).unwrap();
        all.take(&first);
        let second = all.seat(&put(&m, b), 10.0).unwrap();
        all.take(&second);
        let (after, earth) = all.finish();
        assert_eq!(check(&after, &put(&m, a), first.zero_m), None, "{cell}");
        assert_eq!(check(&after, &put(&m, b), second.zero_m), None, "{cell}");
        assert!(second.zero_m > first.zero_m);
        assert_eq!(earth.pads, 2);
    }
}

#[test]
fn no_ground_above_a_low_floor() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |x, y| 10.0 + 0.1 * x + (y / 9.0).sin());
        let m = house(0.1, Vec::new());
        let (seat, after) = build(&hm, &put(&m, middle(cell)), MOVE_MAX_M).unwrap();
        let high = under(&after, middle(cell)).1;
        assert!(high <= seat.zero_m + 0.1 - 0.2 + 1e-4, "{cell} {high}");
    }
}

#[test]
fn a_house_with_a_floor_of_0_08_m_stands_0_12_m_over_the_highest_ground() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |x, _| 0.02 * x);
        let m = house(0.08, Vec::new());
        let at = middle(cell);
        let (seat, after) = build(&hm, &put(&m, at), MOVE_MAX_M).unwrap();
        assert!(!seat.shaped);
        let high = under(&after, at).1;
        assert!(
            (seat.zero_m - high - 0.12).abs() < 1e-4,
            "{}",
            seat.zero_m - high
        );
    }
}

#[test]
fn a_barn_with_the_same_floor_stands_level() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |_, _| 10.0);
        let m = model(Category::Barn, (10.0, 8.0), Some(0.08), 1.8, Vec::new());
        let (seat, _) = build(&hm, &put(&m, middle(cell)), MOVE_MAX_M).unwrap();
        assert!((seat.zero_m - 10.0).abs() < 1e-5, "{}", seat.zero_m);
    }
}

#[test]
fn a_shed_without_a_foundation_and_floor_still_stands_on_flat_ground() {
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let m = model(Category::Shed, (10.0, 8.0), Some(0.0), 0.0, Vec::new());
    let (seat, after) = build(&hm, &put(&m, middle(4.0)), MOVE_MAX_M).unwrap();
    assert!(!seat.shaped);
    assert!((seat.zero_m - 10.02).abs() < 1e-5, "{}", seat.zero_m);
    assert_eq!(check(&after, &put(&m, middle(4.0)), seat.zero_m), None);
}

#[test]
fn a_users_house_at_15_percent_stands_and_tells_its_step() {
    for cell in CELLS {
        // beside a street, whose ground is held
        let hm = buildings::terrain(SIDE_M, cell, |x, _| 0.15 * x);
        let fixed = fixed_where(&hm, |_, y| y <= 3.5 + 1.5 * f64::from(cell));
        let m = house(0.5, vec![south(0.2)]);
        let at = (128.0 + f64::from(cell) / 2.0, 3.5 + 4.0 + 4.0);
        let mut all = Ground::new(&hm, &fixed);
        let seat = all.seat_anyway(&put(&m, at));
        assert!(!seat.shaped);
        assert!(
            (seat.zero_m - (under(&hm, at).1 - 0.3)).abs() < 1e-4,
            "{}",
            seat.zero_m
        );
        let step = seat.zero_m + 0.2 - before_the_door(&hm, at);
        assert!(
            seat.step_m > 0.4 && (seat.step_m - step).abs() < 1e-4,
            "{}",
            seat.step_m
        );
        all.take(&seat);
        assert_eq!(all.finish().0, hm);
    }
}

#[test]
fn a_users_house_gets_its_free_ground_shaped_up_to_a_landmarks_limit() {
    for cell in CELLS {
        let step = 128.0;
        let hm = buildings::terrain(SIDE_M, cell, |_, y| if y <= step { 100.0 } else { 105.0 });
        let fixed = fixed_where(&hm, |_, y| y <= step);
        let m = house(0.6, Vec::new());
        let mut all = Ground::new(&hm, &fixed);
        assert!(all.seat(&put(&m, middle(cell)), MOVE_MAX_M).is_err());
        let seat = all.seat_anyway(&put(&m, middle(cell)));
        assert!(seat.shaped);
        assert_eq!(seat.gap_m, 0.0);
        all.take(&seat);
        let (after, earth) = all.finish();
        assert!(earth.worst_m > MOVE_MAX_M && earth.worst_m <= MOVE_MAX_LANDMARK_M);
        assert_eq!(check(&after, &put(&m, middle(cell)), seat.zero_m), None);
    }
}

#[test]
fn a_users_house_on_a_mountainside_leaves_the_mountain() {
    for cell in CELLS {
        for grade in [0.7, 1.0] {
            let hm = buildings::terrain(SIDE_M, cell, |x, _| grade * x);
            let m = house(0.6, Vec::new());
            let at = middle(cell);
            let mut all = Ground::new(&hm, &free(&hm));
            let seat = all.seat_anyway(&put(&m, at));
            all.take(&seat);
            let (after, earth) = all.finish();
            assert!(
                earth.worst_m <= MOVE_MAX_LANDMARK_M,
                "{cell} {}",
                earth.worst_m
            );
            assert!(!seat.shaped, "{cell} {grade}");
            assert_eq!(after, hm);
            // it stands clear of the ground, and says how far its foundation is in the air
            let (low, high) = under(&hm, at);
            assert!((seat.zero_m - (high - 0.3)).abs() < 1e-4);
            assert!(
                (seat.gap_m - (seat.zero_m - 1.8 - low)).abs() < 1e-4,
                "{}",
                seat.gap_m
            );
            assert!(matches!(
                check(&after, &put(&m, at), seat.zero_m),
                Some(GroundFault::Hanging { .. })
            ));
        }
    }
}

#[test]
fn a_shallow_foundation_under_a_low_floor_tells_its_gap() {
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let m = model(Category::Shed, (10.0, 8.0), Some(0.0), 0.0, Vec::new());
    let (seat, _) = build(&hm, &put(&m, middle(4.0)), MOVE_MAX_M).unwrap();
    assert!((seat.gap_m - 0.02).abs() < 1e-5, "{}", seat.gap_m);
    let house = house(0.6, Vec::new());
    assert_eq!(
        build(&hm, &put(&house, middle(4.0)), MOVE_MAX_M)
            .unwrap()
            .0
            .gap_m,
        0.0
    );
}

#[test]
fn the_floor_of_one_part_wins_over_the_foundation_of_another() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |_, _| 10.0);
        // no ground over 0.2 m under the zero of the first; the second stands on the ground
        let low = model(Category::House, (10.0, 8.0), Some(0.0), 1.8, Vec::new());
        let shallow = model(Category::House, (10.0, 8.0), Some(0.6), 0.1, Vec::new());
        let at = middle(cell);
        let parts = [
            Placed {
                model: &low,
                at,
                yaw: 0.0,
            },
            Placed {
                model: &shallow,
                at: (at.0 + 10.0, at.1),
                yaw: 0.0,
            },
        ];
        let mut all = Ground::new(&hm, &free(&hm));
        let seat = all.seat(&parts, MOVE_MAX_M).unwrap();
        all.take(&seat);
        let (after, _) = all.finish();
        let high = under(&after, at).1;
        assert!(
            high <= seat.zero_m - 0.2 + 1e-4,
            "{cell} {}",
            high - seat.zero_m
        );
        assert_eq!(check(&after, &parts, seat.zero_m), None);
        assert!((seat.gap_m - 0.1).abs() < 1e-4, "{}", seat.gap_m);
    }
}

#[test]
fn a_house_beside_a_landmarks_pad_is_not_charged_its_earth() {
    // held at 100 m to the south; to the north a mound of 5 m under the landmark, and beside it a hollow that makes the
    // house there shape the ground too
    let hm = buildings::terrain(SIDE_M, 4.0, |x, y| {
        if y <= 128.0 {
            100.0
        } else if (120.0..=140.0).contains(&x) {
            105.0
        } else if (144.0..=152.0).contains(&x) {
            99.5
        } else {
            100.0
        }
    });
    let fixed = fixed_where(&hm, |_, y| y <= 128.0);
    let m = house(0.6, Vec::new());
    let (first, second) = (middle(4.0), (middle(4.0).0 + 14.0, middle(4.0).1));
    let mut all = Ground::new(&hm, &fixed);
    let landmark = all.seat(&put(&m, first), MOVE_MAX_LANDMARK_M).unwrap();
    all.take(&landmark);
    let seat = all.seat(&put(&m, second), MOVE_MAX_M).unwrap();
    assert!(seat.shaped);
    all.take(&seat);
    let (after, earth) = all.finish();
    assert!(earth.worst_m > 3.0, "{}", earth.worst_m);
    assert_eq!(check(&after, &put(&m, first), landmark.zero_m), None);
    assert_eq!(check(&after, &put(&m, second), seat.zero_m), None);
}

/// Held at 100 m to the south; to the north a mound of 5 m under the first house, and beside it a hollow.
fn mound_and_hollow() -> (Heightmap, Vec<bool>) {
    let hm = buildings::terrain(SIDE_M, 4.0, |x, y| {
        if y <= 128.0 {
            100.0
        } else if (120.0..=140.0).contains(&x) {
            105.0
        } else if (144.0..=152.0).contains(&x) {
            99.5
        } else {
            100.0
        }
    });
    let fixed = fixed_where(&hm, |_, y| y <= 128.0);
    (hm, fixed)
}

#[test]
fn a_second_house_does_not_cut_deeper_what_a_landmark_has_cut() {
    let (hm, fixed) = mound_and_hollow();
    let m = house(0.6, Vec::new());
    // its door needs the ground 1.4 m lower than the landmark left it, 4.5 m under the mound
    let with_door = house(0.6, vec![south(0.2)]);
    let second = (middle(4.0).0 + 14.0, middle(4.0).1);
    let mut all = Ground::new(&hm, &fixed);
    let landmark = all
        .seat(&put(&m, middle(4.0)), MOVE_MAX_LANDMARK_M)
        .unwrap();
    all.take(&landmark);
    assert_eq!(
        all.seat(&put(&with_door, second), MOVE_MAX_M).err(),
        Some(NoHeight::TooMuchEarth)
    );
}

#[test]
fn a_chain_of_houses_does_not_add_up() {
    let m = house(0.6, vec![south(0.2)]);
    let north = house(0.6, vec![door((0.0, 4.0), (0.0, 1.0), 0.2, false)]);
    let bare = house(0.6, Vec::new());
    let mut taken = 0;
    for case in 2900..3000 {
        let phase = f64::from(case);
        let cell = CELLS[usize::from(case % 2 == 1)];
        let hm = buildings::terrain(SIDE_M, cell, |x, y| {
            100.0
                + 0.04 * f64::from(case % 9) * x
                + 0.5 * f64::from(case % 11) * ((x + 7.0 * phase) / 9.0).sin()
                + 0.4 * f64::from(case % 7) * ((y + 3.0 * phase) / 7.0).cos()
        });
        let mut all = Ground::new(&hm, &free(&hm));
        let mut largest: f64 = 0.0;
        for i in 0..14 {
            let at = (60.0 + 11.0 * f64::from(i), 128.0 + f64::from(i % 3));
            let (model, limit) = if i % 4 == 0 {
                (&bare, MOVE_MAX_LANDMARK_M)
            } else if i % 2 == 0 {
                (&m, MOVE_MAX_M)
            } else {
                (&north, MOVE_MAX_M)
            };
            if let Ok(seat) = all.seat(&put(model, at), limit) {
                all.take(&seat);
                largest = largest.max(limit);
                taken += 1;
                let (_, earth) = all.clone().finish();
                assert!(
                    earth.worst_m <= largest + 2e-3,
                    "case {case}, house {i}: {}",
                    earth.worst_m
                );
            }
        }
    }
    assert!(taken > 100, "{taken}");
}

/// A house of 3 x 3 m: its pad is small enough to stand on a slope of 1:1.5 within a landmark's earth.
fn small() -> BuildingModel {
    model(Category::House, (3.0, 3.0), Some(0.6), 1.8, Vec::new())
}

#[test]
fn a_slope_that_never_meets_the_terrain_again_is_too_much_earth() {
    let hm = buildings::terrain(SIDE_M, 4.0, |x, _| SLOPE * x);
    let m = small();
    let mut all = Ground::new(&hm, &free(&hm));
    assert_eq!(
        all.seat(&put(&m, middle(4.0)), MOVE_MAX_LANDMARK_M).err(),
        Some(NoHeight::TooMuchEarth)
    );
    let seat = all.seat_anyway(&put(&m, middle(4.0)));
    assert!(!seat.shaped);
    all.take(&seat);
    assert_eq!(all.finish().0, hm);
}

#[test]
fn shaped_ground_ends_40_m_from_the_pad() {
    let mut shaped = 0;
    // flat, then falling at 1:1.5: the graded slope runs beside the terrain
    for at in -16..=16 {
        let hm = buildings::terrain(SIDE_M, 4.0, |x, _| 400.0 - SLOPE * (x - 128.0).max(0.0));
        let m = house(0.6, Vec::new());
        let at = (130.0 + f64::from(at), 130.0);
        let Ok((seat, after)) = build(&hm, &put(&m, at), MOVE_MAX_LANDMARK_M) else {
            continue;
        };
        shaped += usize::from(seat.shaped);
        for (v, (before, after)) in hm.h.iter().zip(&after.h).enumerate() {
            if (before - after).abs() > 1e-3 {
                let size = hm.size as usize;
                let (x, y) = (metres(v % size, 4.0), metres(v / size, 4.0));
                // the pad reaches at most 11 m from the house's middle
                let away = (x - at.0).hypot(y - at.1);
                assert!(away <= SLOPE_REACH_M + 11.0, "{away} at {}", at.0);
            }
        }
    }
    assert!(shaped > 3, "{shaped}");
}

#[test]
fn a_sill_that_is_no_number_is_no_floor() {
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    for sill in [f64::NEG_INFINITY, f64::NAN, f64::INFINITY] {
        let mut m = house(
            0.0,
            vec![south(sill), door((0.0, 4.0), (0.0, 1.0), 0.1, false)],
        );
        m.shape.floor = None;
        let (seat, _) = build(&hm, &put(&m, middle(4.0)), MOVE_MAX_M).unwrap();
        assert!((seat.zero_m - 10.1).abs() < 1e-5, "{sill} {}", seat.zero_m);
    }
}

#[test]
fn a_shaped_house_is_allowed_where_the_mean_would_ask_for_too_much() {
    // the mean cuts 2.8 and 2.9 m here, and fills far less than the 2.5 m there are
    for (cell, slope) in [(4.0, 0.31), (16.0, 0.4)] {
        let hm = buildings::terrain(SIDE_M, cell, |x, _| slope * x);
        let m = house(0.6, Vec::new());
        let at = middle(cell);
        let (seat, after) = build(&hm, &put(&m, at), MOVE_MAX_M).unwrap();
        assert!(seat.shaped);
        assert_eq!(check(&after, &put(&m, at), seat.zero_m), None);
        // cut and fill are as large as each other: 0.3 m up, 1.6 m down
        let mean = hm.sample_game(at.0, at.1);
        assert!(
            (seat.zero_m - mean - 0.64).abs() < 2e-3,
            "{}",
            seat.zero_m - mean
        );
    }
}

/// The position of vertex or cell `i` along a side.
fn metres(i: usize, cell: f64) -> f64 {
    f64::from(u32::try_from(i).unwrap()) * cell
}

/// The largest change of a height for a house of 10 x 8 m with a floor of 0.6 m at `at`, if its zero were `z`:
/// the rule of the design, written again over the whole map.
struct Scan {
    /// For each vertex: the height, how far under and over the zero it may be.
    vertices: Vec<(f64, f64, f64)>,
}

impl Scan {
    fn new(hm: &Heightmap, at: Point, with_door: bool) -> Scan {
        let c = f64::from(hm.cell_m);
        let size = hm.size as usize;
        let (x0, x1, y0, y1) = (at.0 - 5.0, at.0 + 5.0, at.1 - 4.0, at.1 + 4.0);
        let mut flat = std::collections::BTreeMap::new();
        for row in 0..size - 1 {
            for col in 0..size - 1 {
                let (left, low) = (metres(col, c), metres(row, c));
                let dx = (x0 - (left + c)).max(left - x1).max(0.0);
                let dy = (y0 - (low + c)).max(low - y1).max(0.0);
                // the 2 m in front of the south door
                let front = with_door
                    && left <= at.0 + 0.6
                    && left + c >= at.0 - 0.6
                    && low <= y0
                    && low + c >= y0 - 2.0;
                if dx.hypot(dy) <= 1.5 || front {
                    let v = row * size + col;
                    let down = if front { 0.2 } else { 1.6 };
                    for v in [v, v + 1, v + size, v + size + 1] {
                        let d: &mut f64 = flat.entry(v).or_insert(down);
                        *d = d.min(down);
                    }
                }
            }
        }
        let place = |v: usize| (metres(v % size, c), metres(v / size, c));
        let rim = hull(&flat.keys().map(|&v| place(v)).collect::<Vec<_>>());
        let outside = |p: Point| {
            let edges = || rim.iter().zip(rim.iter().cycle().skip(1));
            let inside = edges()
                .all(|(a, b)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) >= -1e-9);
            if inside {
                0.0
            } else {
                edges()
                    .map(|(&a, &b)| segment_distance(p, a, b))
                    .fold(f64::INFINITY, f64::min)
            }
        };
        let vertices =
            hm.h.iter()
                .enumerate()
                .map(|(v, &h)| {
                    let (down, out) = match flat.get(&v) {
                        Some(&d) => (d, 0.0),
                        None => (1.6, SLOPE * outside(place(v))),
                    };
                    (f64::from(h), down + out, 0.3 + out)
                })
                .collect();
        Scan { vertices }
    }

    fn largest(&self, z: f64) -> f64 {
        self.vertices
            .iter()
            .map(|&(h, under, over)| (z - under - h).max(h - z - over))
            .fold(0.0, f64::max)
    }
}

/// The mean of the ground under the house.
fn mean_under(hm: &Heightmap, at: Point) -> f64 {
    let mut sum = 0.0;
    for i in 0..40 {
        for j in 0..32 {
            sum += hm.sample_game(
                at.0 - 5.0 + 0.25 * (f64::from(i) + 0.5),
                at.1 - 4.0 + 0.25 * (f64::from(j) + 0.5),
            );
        }
    }
    sum / 1280.0
}

#[test]
fn a_shaped_house_takes_the_zero_with_the_least_earth() {
    let mut state: u64 = 20_261_226;
    let mut random = |from: f64, to: f64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        from + (to - from) * f64::from(u32::try_from(state >> 40).unwrap()) / f64::from(1_u32 << 24)
    };
    let mut shaped = 0;
    for case in 0..60 {
        let cell = CELLS[case % 2];
        let slopes = [random(-0.25, 0.25), random(-0.25, 0.25)];
        let waves = [random(-2.0, 2.0), random(-2.0, 2.0)];
        let hm = buildings::terrain(SIDE_M, cell, |x, y| {
            100.0
                + slopes[0] * x
                + slopes[1] * y
                + waves[0] * (x / 23.0).sin()
                + waves[1] * (y / 31.0).cos()
        });
        let at = (random(100.0, 150.0), random(100.0, 150.0));
        let with_door = case % 3 == 0;
        let m = house(
            0.6,
            if with_door {
                vec![south(0.2)]
            } else {
                Vec::new()
            },
        );
        let mut all = Ground::new(&hm, &free(&hm));
        let Ok(seat) = all.seat(&put(&m, at), 20.0) else {
            panic!("case {case} has no height");
        };
        if !seat.shaped {
            continue;
        }
        shaped += 1;
        let scan = Scan::new(&hm, at, with_door);
        let (low, high) = hm.min_max();
        // the heights of these maps span far less than 1000 m
        let steps: Vec<f64> = (0..100_000_u32)
            .map(|i| f64::from(low) + 0.01 * f64::from(i))
            .take_while(|z| *z <= f64::from(high))
            .collect();
        let least = steps
            .iter()
            .map(|&z| scan.largest(z))
            .fold(f64::INFINITY, f64::min);
        let mean = mean_under(&hm, at);
        let nearest = steps
            .iter()
            .copied()
            .filter(|&z| scan.largest(z) <= least + 0.01)
            .min_by(|a, b| (a - mean).abs().total_cmp(&(b - mean).abs()))
            .unwrap();
        assert!(
            scan.largest(seat.zero_m) <= least + 0.011,
            "case {case}: {} against {least}",
            scan.largest(seat.zero_m)
        );
        assert!(
            (seat.zero_m - nearest).abs() <= 0.03,
            "case {case}: {} against {nearest}",
            seat.zero_m
        );
        all.take(&seat);
        let (_, earth) = all.finish();
        assert!(
            earth.worst_m <= least + 0.012,
            "case {case}: {}",
            earth.worst_m
        );
    }
    assert!(shaped >= 30, "{shaped}");
}

#[test]
fn a_house_at_the_map_edge_does_not_panic() {
    for cell in CELLS {
        let mut hm = buildings::terrain(SIDE_M, cell, |x, _| 10.0 + 0.05 * x);
        let m = house(0.6, vec![south(0.2)]);
        let side = f64::from(SIDE_M);
        let places = [
            (0.0, 0.0),
            (-50.0, -50.0),
            (side, side),
            (1e12, 0.0),
            (f64::NAN, 10.0),
            (10.0, f64::INFINITY),
        ];
        for at in places {
            let all = Ground::new(&hm, &free(&hm));
            assert_eq!(
                all.seat(&put(&m, at), MOVE_MAX_M).err(),
                Some(NoHeight::Fixed),
                "{at:?}"
            );
            assert!(all.seat_anyway(&put(&m, at)).zero_m.is_finite(), "{at:?}");
            let _ = check(&hm, &put(&m, at), 1.0);
        }
        // the pad may reach over the edge
        let near = (5.5, 4.5 + 2.0);
        let all = Ground::new(&hm, &free(&hm));
        assert!(all.seat(&put(&m, near), MOVE_MAX_M).is_ok());
        // no data under the house
        hm.h.fill(f32::NAN);
        let all = Ground::new(&hm, &free(&hm));
        assert_eq!(
            all.seat(&put(&m, middle(cell)), MOVE_MAX_M).err(),
            Some(NoHeight::Fixed)
        );
        assert!(all.seat_anyway(&put(&m, middle(cell))).zero_m.is_finite());
        assert_eq!(
            check(&hm, &put(&m, middle(cell)), 1.0),
            Some(GroundFault::NoData)
        );
    }
}

/// The ground climbs to the north by 30 %, and the vertices east of the cells the house touches are held and lie
/// 1 m under it: a bank beside the house, not under it. 4 m cells only, where a corner of a cell the outline touches is
/// beside the house; on 16 m cells every corner is one of a cell the outline touches.
fn bank_beside_the_house() -> (Heightmap, Vec<bool>) {
    let hm = buildings::terrain(SIDE_M, 4.0, |x, y| {
        if x >= 140.0 { 0.3 * y - 1.0 } else { 0.3 * y }
    });
    let fixed = fixed_where(&hm, |x, _| x >= 140.0);
    (hm, fixed)
}

#[test]
fn a_held_bank_beside_the_house_does_not_count() {
    let (hm, fixed) = bank_beside_the_house();
    let m = house(0.6, Vec::new());
    let at = middle(4.0);
    let mut all = Ground::new(&hm, &fixed);
    let seat = all.seat(&put(&m, at), MOVE_MAX_M).unwrap();
    all.take(&seat);
    let (after, _) = all.finish();
    assert_eq!(check(&after, &put(&m, at), seat.zero_m), None);
    for ((before, after), held) in hm.h.iter().zip(&after.h).zip(&fixed) {
        if *held {
            assert_eq!(before.to_bits(), after.to_bits());
        }
    }
}

#[test]
fn held_ground_under_a_corner_counts_only_where_the_house_is() {
    // the ground climbs to the east, and the far corner of the held cell north-east of the house is 3 m under it: were
    // the cell to count with its corners, the zero would have to go down there, though no wall stands near it
    let at = middle(4.0);
    let hole = (136.0, 136.0);
    let hm = buildings::terrain(SIDE_M, 4.0, |x, y| {
        if (x - hole.0).abs() < 1e-9 && (y - hole.1).abs() < 1e-9 {
            9.75
        } else {
            10.0 + 0.25 * (x - 125.0)
        }
    });
    let fixed = fixed_where(&hm, |x, y| x >= 132.0 && y >= 132.0);
    let m = house(0.6, Vec::new());
    let mut all = Ground::new(&hm, &fixed);
    let seat = all.seat(&put(&m, at), MOVE_MAX_M).unwrap();
    all.take(&seat);
    let (after, _) = all.finish();
    assert_eq!(check(&after, &put(&m, at), seat.zero_m), None);
    // 3 m over the hole, and as high as the ground under the walls needs
    assert!(seat.zero_m > 12.0, "{}", seat.zero_m);
    for ((before, after), held) in hm.h.iter().zip(&after.h).zip(&fixed) {
        if *held {
            assert_eq!(before.to_bits(), after.to_bits());
        }
    }
}

#[test]
fn a_street_through_the_house_still_refuses_it() {
    // a street 5 m under the ground, held, through the middle of the house: no zero fits it and the ground under
    // the walls that is not the street
    let at = middle(4.0);
    let hm = buildings::terrain(SIDE_M, 4.0, |_, y| {
        if (128.0..=132.0).contains(&y) {
            5.0
        } else {
            10.0
        }
    });
    let fixed = fixed_where(&hm, |_, y| (124.0..=136.0).contains(&y));
    let m = house(0.6, Vec::new());
    assert_eq!(
        Ground::new(&hm, &fixed)
            .seat(&put(&m, at), MOVE_MAX_M)
            .err(),
        Some(NoHeight::Fixed)
    );
}

/// A shape kept free, with nothing else around it.
/// What surrounds a road along `line`, `half` m to each side.
fn road(line: &[Point], half: f64) -> Surroundings {
    let mut around = Surroundings::default();
    around.kept.push(kept(
        KeepKind::Road,
        Outline::Strip {
            line: line.to_vec(),
            half_m: half,
        },
    ));
    around
}

/// The place of a vertex, in map metres.
fn place(hm: &Heightmap, v: usize) -> Point {
    let c = f64::from(hm.cell_m);
    let size = hm.size as usize;
    (
        f64::from(u32::try_from(v % size).unwrap()) * c,
        f64::from(u32::try_from(v / size).unwrap()) * c,
    )
}

/// How far `p` is from the rectangle between the two corners, 0 inside.
fn outside(p: Point, (lo, hi): (Point, Point)) -> f64 {
    let dx = (lo.0 - p.0).max(p.0 - hi.0).max(0.0);
    let dy = (lo.1 - p.1).max(p.1 - hi.1).max(0.0);
    dx.hypot(dy)
}

#[test]
fn the_ground_under_a_road_is_held_and_no_more() {
    // straight, diagonal and across, narrow and wide
    let lines: [([Point; 2], f64); 4] = [
        ([(40.0, 100.0), (200.0, 100.0)], 3.5),
        ([(60.0, 60.0), (190.0, 190.0)], 1.5),
        ([(120.0, 40.0), (120.0, 210.0)], 7.0),
        ([(40.0, 180.0), (200.0, 170.0)], 2.0),
    ];
    for cell in CELLS {
        for (line, half) in lines {
            let hm = buildings::terrain(SIDE_M, cell, |x, y| 100.0 + 0.2 * x + 0.1 * y);
            let held = held_ground(&hm, &road(&line, half));
            assert!(held.iter().any(|&h| h), "{cell} {line:?}");
            // every free vertex 5 m up
            let mut moved = hm.clone();
            for (h, fixed) in moved.h.iter_mut().zip(&held) {
                if !fixed {
                    *h += 5.0;
                }
            }
            // no height the road lies on changes
            let (a, b) = (line[0], line[1]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length = dx.hypot(dy);
            let (nx, ny) = (-dy / length, dx / length);
            for i in 0..=16 {
                let t = f64::from(i) / 16.0;
                for across in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                    let at = (
                        a.0 + dx * t + nx * half * across,
                        a.1 + dy * t + ny * half * across,
                    );
                    assert_eq!(
                        hm.sample_game(at.0, at.1).to_bits(),
                        moved.sample_game(at.0, at.1).to_bits(),
                        "{cell} {line:?} at {t} {across}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_vertex_beside_an_axis_parallel_road_is_free() {
    for cell in CELLS {
        let half = 1.5;
        let hm = buildings::terrain(SIDE_M, cell, |_, _| 10.0);
        let held = held_ground(&hm, &road(&[(10.0, 0.0), (246.0, 0.0)], half));
        let c = f64::from(cell);
        let edge = half + ROAD_HOLD_M;
        for (v, fixed) in held.iter().enumerate() {
            let p = place(&hm, v);
            if !(10.0..=246.0).contains(&p.0) {
                continue;
            }
            // what the surface lies on is held, and so are the corners of the cells it touches, one cell beside it
            if p.1.abs() <= edge {
                assert!(*fixed, "under {cell} {p:?}");
            }
            // 1.4 cells beside the surface is free
            if p.1 >= edge + 1.4 * c {
                assert!(!*fixed, "beside {cell} {p:?}");
            }
        }
    }
}

#[test]
fn rails_water_lots_and_models_hold_their_ground() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |_, _| 10.0);
        let c = f64::from(cell);
        // a rail bed: half its width and one and a half cells
        let mut around = Surroundings::default();
        around.kept.push(kept(
            KeepKind::RailBed,
            Outline::Strip {
                line: vec![(40.0, 60.0), (200.0, 60.0)],
                half_m: 2.0,
            },
        ));
        let held = held_ground(&hm, &around);
        let reach = 2.0 + 1.5 * c;
        for (v, fixed) in held.iter().enumerate() {
            let near = segment_distance(place(&hm, v), (40.0, 60.0), (200.0, 60.0)) <= reach;
            assert_eq!(*fixed, near, "rail {cell} {:?}", place(&hm, v));
        }
        // a water bank: the same
        let mut around = Surroundings::default();
        around.kept.push(kept(
            KeepKind::WaterBank,
            Outline::Strip {
                line: vec![(30.0, 220.0), (220.0, 220.0)],
                half_m: 3.0,
            },
        ));
        let held = held_ground(&hm, &around);
        let reach = 3.0 + 1.5 * c;
        for (v, fixed) in held.iter().enumerate() {
            let near = segment_distance(place(&hm, v), (30.0, 220.0), (220.0, 220.0)) <= reach;
            assert_eq!(*fixed, near, "water {cell} {:?}", place(&hm, v));
        }
        // a lot: inside and one cell around (a model the user placed holds less, see below)
        for (kind, lo, hi) in [(KeepKind::Lot, (60.0, 140.0), (120.0, 200.0))] {
            let mut around = Surroundings::default();
            around.kept.push(kept(
                kind,
                Outline::Ring {
                    outer: vec![lo, (hi.0, lo.1), hi, (lo.0, hi.1)],
                    holes: Vec::new(),
                },
            ));
            let held = held_ground(&hm, &around);
            for (v, fixed) in held.iter().enumerate() {
                let inside = outside(place(&hm, v), (lo, hi)) <= c;
                assert_eq!(*fixed, inside, "{kind:?} {cell} {:?}", place(&hm, v));
            }
        }
    }
}

/// The heights of `hm` with every free vertex `by` m up.
fn lifted(hm: &Heightmap, held: &[bool], by: f32) -> Heightmap {
    let mut moved = hm.clone();
    for (h, fixed) in moved.h.iter_mut().zip(held) {
        if !fixed {
            *h += by;
        }
    }
    moved
}

/// Asserts that the ground reads the same before and after at every point, as the game reads it.
fn same_ground(before: &Heightmap, after: &Heightmap, points: &[Point], what: &str) {
    for p in points {
        assert_eq!(
            before.sample_game(p.0, p.1).to_bits(),
            after.sample_game(p.0, p.1).to_bits(),
            "{what} at {p:?}"
        );
    }
}

#[test]
fn a_placed_model_holds_the_ground_it_lies_on() {
    let lo = (100.0, 100.0);
    let hi = (140.0, 130.0);
    for cell in CELLS {
        let c = f64::from(cell);
        let hm = buildings::terrain(SIDE_M, cell, |x, y| 100.0 + 0.2 * x + 0.1 * y);
        let mut around = Surroundings::default();
        around.kept.push(kept(
            KeepKind::PlacedModel,
            Outline::Ring {
                outer: vec![lo, (hi.0, lo.1), hi, (lo.0, hi.1)],
                holes: Vec::new(),
            },
        ));
        let held = held_ground(&hm, &around);
        assert!(held.iter().any(|&h| h), "{cell}");
        // every free vertex 5 m up: what the model lies on does not change
        let moved = lifted(&hm, &held, 5.0);
        let mut points = Vec::new();
        for i in 0..=16 {
            for j in 0..=16 {
                points.push((
                    lo.0 + (hi.0 - lo.0) * f64::from(i) / 16.0,
                    lo.1 + (hi.1 - lo.1) * f64::from(j) / 16.0,
                ));
            }
        }
        same_ground(&hm, &moved, &points, &format!("model {cell}"));
        // and no more: 1.4 cells beside it is free, and so is the ground under it held
        for (v, fixed) in held.iter().enumerate() {
            let p = place(&hm, v);
            let out = outside(p, (lo, hi));
            if out >= 1.4 * c + ROAD_HOLD_M {
                assert!(!*fixed, "beside {cell} {p:?}");
            }
            if out <= ROAD_HOLD_M {
                assert!(*fixed, "under {cell} {p:?}");
            }
        }
    }
}

#[test]
fn a_bent_road_keeps_its_surface_and_the_wedge() {
    // an L: east along y = 100, then north
    let (west, bend, north) = ((40.0, 100.0), (140.0, 100.0), (140.0, 180.0));
    let half = 3.0;
    for cell in CELLS {
        let c = f64::from(cell);
        let hm = buildings::terrain(SIDE_M, cell, |x, y| 100.0 + 0.2 * x + 0.1 * y);
        let held = held_ground(&hm, &road(&[west, bend, north], half));
        assert!(held.iter().any(|&h| h), "{cell}");
        let moved = lifted(&hm, &held, 5.0);
        let mut points = Vec::new();
        for (a, b) in [(west, bend), (bend, north)] {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length = dx.hypot(dy);
            let (nx, ny) = (-dy / length, dx / length);
            for i in 0..=16 {
                let t = f64::from(i) / 16.0;
                for across in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                    points.push((
                        a.0 + dx * t + nx * half * across,
                        a.1 + dy * t + ny * half * across,
                    ));
                }
            }
        }
        // the wedge outside the bend: in neither arm, but on the road
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            points.push((bend.0 + half * t, bend.1 + half * t));
        }
        same_ground(&hm, &moved, &points, &format!("bend {cell}"));
        // 1.4 cells beside the surface and beside the bend is free
        for (v, fixed) in held.iter().enumerate() {
            let p = place(&hm, v);
            let to_line = segment_distance(p, west, bend).min(segment_distance(p, bend, north));
            let to_bend = (p.0 - bend.0).hypot(p.1 - bend.1);
            if to_line.min(to_bend) >= half + 1.4 * c + ROAD_HOLD_M {
                assert!(!*fixed, "beside the bend {cell} {p:?}");
            }
        }
    }
}

#[test]
fn a_deck_holds_the_ground_under_it() {
    let deck = |outline: Outline| {
        let mut around = Surroundings::default();
        around.kept.push(kept(KeepKind::Deck, outline));
        around
    };
    // the deck of a road bridge: a ring, the footprint of the bridge
    let lo = (60.0, 96.0);
    let hi = (100.0, 104.0);
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |x, y| 100.0 + 0.2 * x + 0.1 * y);
        let around = deck(Outline::Ring {
            outer: vec![lo, (hi.0, lo.1), hi, (lo.0, hi.1)],
            holes: Vec::new(),
        });
        let held = held_ground(&hm, &around);
        let moved = lifted(&hm, &held, 5.0);
        let mut points = Vec::new();
        for i in 0..=16 {
            for j in 0..=16 {
                points.push((
                    lo.0 + (hi.0 - lo.0) * f64::from(i) / 16.0,
                    lo.1 + (hi.1 - lo.1) * f64::from(j) / 16.0,
                ));
            }
        }
        same_ground(&hm, &moved, &points, &format!("road deck {cell}"));
        // the deck of a railway bridge: a strip as wide as its bed
        let line = [(60.0, 130.0), (110.0, 130.0)];
        let half = 3.0;
        let around = deck(Outline::Strip {
            line: line.to_vec(),
            half_m: half,
        });
        let held = held_ground(&hm, &around);
        assert!(held.iter().any(|&h| h), "rail deck {cell}");
        let moved = lifted(&hm, &held, 5.0);
        let mut points = Vec::new();
        for i in 0..=16 {
            let t = f64::from(i) / 16.0;
            for across in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                points.push((
                    line[0].0 + (line[1].0 - line[0].0) * t,
                    line[0].1 + half * across,
                ));
            }
        }
        same_ground(&hm, &moved, &points, &format!("rail deck {cell}"));
    }
}

#[test]
fn check_tells_ground_inside_and_a_hanging_foundation() {
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let m = house(0.5, Vec::new());
    let parts = put(&m, middle(4.0));
    assert_eq!(check(&hm, &parts, 10.0), None);
    let Some(GroundFault::Buried { over_m }) = check(&hm, &parts, 9.0) else {
        panic!("not buried");
    };
    assert!((over_m - 0.5).abs() < 1e-6);
    let Some(GroundFault::Hanging { gap_m }) = check(&hm, &parts, 12.0) else {
        panic!("not hanging");
    };
    assert!((gap_m - 0.2).abs() < 1e-6);
}

#[test]
fn a_palace_stands_on_one_height() {
    for cell in CELLS {
        let hm = buildings::terrain(SIDE_M, cell, |x, _| 0.06 * x);
        let m = house(0.6, vec![south(0.2)]);
        let at = middle(cell);
        let parts: Vec<Placed> = [-10.0, 0.0, 10.0]
            .into_iter()
            .map(|dx| Placed {
                model: &m,
                at: (at.0 + dx, at.1),
                yaw: 0.0,
            })
            .collect();
        let mut all = Ground::new(&hm, &free(&hm));
        let seat = all.seat(&parts, MOVE_MAX_LANDMARK_M).unwrap();
        all.take(&seat);
        let (after, _) = all.finish();
        assert_eq!(check(&after, &parts, seat.zero_m), None, "{cell}");
        // 30 m at 6 % rise 1.8 m: more than the 1.9 m of one house leaves with the doors
        assert!(seat.shaped, "{cell}");
        assert!(seat.step_m <= 0.4 + 1e-3);
        for part in &parts {
            let step = seat.zero_m + 0.2 - before_the_door(&after, part.at);
            assert!(step <= 0.4 + 1e-3, "{cell} {step}");
        }
    }
}

/// A random terrain of three waves and slopes.
fn waves(cell: f32, shape: [f64; 5]) -> Heightmap {
    let [east, north, long, wide, small] = shape;
    buildings::terrain(SIDE_M, cell, |x, y| {
        east * x
            + north * y
            + long * (x / 23.0).sin()
            + wide * (y / 31.0).cos()
            + small * ((x + y) / 7.0).sin()
    })
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 96,
        rng_seed: RngSeed::Fixed(20_261_226),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/buildings-ground.txt",
        ))),
        ..ProptestConfig::default()
    })]

    #[test]
    fn after_finish_check_is_clean(
        coarse in any::<bool>(),
        shape in [-0.2..0.2f64, -0.2..0.2f64, -3.0..3.0f64, -3.0..3.0f64, -0.4..0.4f64],
        places in prop::collection::vec((20.0..236.0f64, 20.0..236.0f64, 0.0..6.3f64, 0..4usize), 1..12),
        fixed_from in 0.0..400.0f64,
        // held strips of road and rail: where a wall may not go and the ground may not change
        bands in prop::collection::vec((20.0..236.0f64, 20.0..236.0f64, 0.0..6.3f64, 1.0..24.0f64), 0..3),
    ) {
        let cell = if coarse { 16.0 } else { 4.0 };
        let hm = waves(cell, shape);
        let fixed = fixed_where(&hm, |x, y| {
            (x + y > fixed_from && x + y < fixed_from + 20.0)
                || bands.iter().any(|&(bx, by, turn, wide)| {
                    let (sin, cos) = turn.sin_cos();
                    ((x - bx) * cos + (y - by) * sin).abs() <= wide / 2.0
                })
        });
        let models = [
            house(0.6, vec![south(0.2)]),
            house(0.08, Vec::new()),
            model(Category::Barn, (16.0, 9.0), None, 0.1, vec![south(0.05)]),
            house(0.5, vec![door((5.0, 0.0), (1.0, 0.0), 0.9, false)]),
        ];
        let mut all = Ground::new(&hm, &fixed);
        let mut accepted = Vec::new();
        for (x, y, yaw, which) in places {
            let parts = [Placed { model: &models[which], at: (x, y), yaw }];
            if let Ok(seat) = all.seat(&parts, MOVE_MAX_LANDMARK_M) {
                all.take(&seat);
                accepted.push((parts, seat.zero_m, which));
            }
        }
        let (after, earth) = all.finish();
        prop_assert!(earth.worst_m <= MOVE_MAX_LANDMARK_M + 1e-3);
        for ((before, after), fixed) in hm.h.iter().zip(&after.h).zip(&fixed) {
            prop_assert!(!fixed || before.to_bits() == after.to_bits());
        }
        for (parts, zero, which) in &accepted {
            prop_assert_eq!(check(&after, parts, *zero), None);
            // and the closer bounds of the placing, sampled on its own
            let m = &models[*which];
            let part = parts[0];
            let (up, down) = [(0.3, 1.6), (-0.12, 1.6), (0.03, 0.07), (0.3, 1.6)][*which];
            let (sin, cos) = part.yaw.sin_cos();
            let (a, b) = m.shape.rect.half;
            // the step at the door, where the floor does not ask for more
            if let Some(entrance) = m.shape.entrances.first() {
                let most = if *which == 3 { 0.7 } else { 0.4 };
                for along in [0.0, 0.7, 1.4, 2.0] {
                    for side in [-0.6, 0.0, 0.6] {
                        let (ex, ez) = entrance.dir;
                        let x = entrance.at.0 + ex * along - ez * side;
                        let z = entrance.at.1 + ez * along + ex * side;
                        let h = after.sample_game(
                            part.at.0 + x * cos + z * sin,
                            part.at.1 + z * cos - x * sin,
                        );
                        let step = zero + entrance.sill - h;
                        prop_assert!(step <= most + 0.05, "step {step} {which}");
                    }
                }
            }
            for i in 0..=20 {
                for j in 0..=20 {
                    let x = -a + a * f64::from(i) / 10.0;
                    let z = -b + b * f64::from(j) / 10.0;
                    let h = after.sample_game(part.at.0 + x * cos + z * sin, part.at.1 + z * cos - x * sin);
                    prop_assert!(h <= zero + up + 0.05, "over {} {}", h - zero, which);
                    prop_assert!(h >= zero - down - 0.05, "under {} {}", zero - h, which);
                }
            }
        }
    }
}
