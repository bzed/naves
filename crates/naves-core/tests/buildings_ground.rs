// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The height of a building and the ground under it (design 6.8).

#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

use naves_core::buildings::{
    BuildingModel, Category, Entrance, EntranceKind, Ground, GroundFault, MOVE_MAX_LANDMARK_M,
    MOVE_MAX_M, NoHeight, Placed, SLOPE, Seat, Shape, Style, check,
};
use naves_core::flat::{Point, Rect};
use naves_core::heightmap::Heightmap;
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, RngSeed};

/// The cell sizes of the example map and of large ones.
const CELLS: [f32; 2] = [4.0, 16.0];
/// The side of the test maps in metres.
const SIDE_M: f32 = 256.0;

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "small whole numbers"
)]
fn terrain(cell: f32, height: impl Fn(f64, f64) -> f64) -> Heightmap {
    let size = (SIDE_M / cell) as u32 + 1;
    let mut h = Vec::new();
    for row in 0..size {
        for col in 0..size {
            let c = f64::from(cell);
            h.push(height(f64::from(col) * c, f64::from(row) * c) as f32);
        }
    }
    Heightmap {
        size,
        cell_m: cell,
        h,
    }
}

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

#[test]
fn flat_ground_stays() {
    for cell in CELLS {
        let hm = terrain(cell, |_, _| 10.0);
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

#[test]
fn a_gentle_slope_stays_and_the_foundation_covers_it() {
    for cell in CELLS {
        let hm = terrain(cell, |x, _| 0.05 * x);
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
        let hm = terrain(cell, |x, _| 0.22 * x);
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
    let hm = terrain(cell, |x, _| grade * x);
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
        let hm = terrain(cell, |x, y| 3.0 * (x / 17.0).sin() + 2.0 * (y / 11.0).cos());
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

/// A house over a step in the ground: held at 0 to the south, free and 5 m higher to the north.
fn over_a_step(cell: f32, max_move: f64) -> Result<(Seat, Heightmap, Heightmap), NoHeight> {
    let step = 128.0;
    let hm = terrain(cell, |_, y| if y <= step { 0.0 } else { 5.0 });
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
    let hm = terrain(cell, |_, y| 0.12 * y);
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
        assert!(with.zero_m > without.zero_m + 0.1, "{cell}");
        assert_eq!(with.step_m, 0.0);
        assert!(with.zero_m + 0.4 - before_the_door(&after, middle(cell)) > 0.4);
    }
}

#[test]
fn a_door_on_an_upper_floor_does_not_count() {
    for cell in CELLS {
        let hm = terrain(cell, |_, y| 0.12 * y);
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
        let hm = terrain(cell, |_, _| 10.0);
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
        let hm = terrain(cell, |_, _| 10.0);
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
        let hm = terrain(cell, |x, _| 0.22 * x);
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
        let hm = terrain(cell, |x, y| 10.0 + 0.1 * x + (y / 9.0).sin());
        let m = house(0.1, Vec::new());
        let (seat, after) = build(&hm, &put(&m, middle(cell)), MOVE_MAX_M).unwrap();
        let high = under(&after, middle(cell)).1;
        assert!(high <= seat.zero_m + 0.1 - 0.2 + 1e-4, "{cell} {high}");
    }
}

#[test]
fn a_house_with_a_floor_of_0_08_m_stands_0_12_m_over_the_highest_ground() {
    for cell in CELLS {
        let hm = terrain(cell, |x, _| 0.02 * x);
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
        let hm = terrain(cell, |_, _| 10.0);
        let m = model(Category::Barn, (10.0, 8.0), Some(0.08), 1.8, Vec::new());
        let (seat, _) = build(&hm, &put(&m, middle(cell)), MOVE_MAX_M).unwrap();
        assert!((seat.zero_m - 10.0).abs() < 1e-5, "{}", seat.zero_m);
    }
}

#[test]
fn a_shed_without_a_foundation_and_floor_still_stands_on_flat_ground() {
    let hm = terrain(4.0, |_, _| 10.0);
    let m = model(Category::Shed, (10.0, 8.0), Some(0.0), 0.0, Vec::new());
    let (seat, after) = build(&hm, &put(&m, middle(4.0)), MOVE_MAX_M).unwrap();
    assert!(!seat.shaped);
    assert!((seat.zero_m - 10.02).abs() < 1e-5, "{}", seat.zero_m);
    assert_eq!(check(&after, &put(&m, middle(4.0)), seat.zero_m), None);
}

#[test]
fn a_users_house_at_15_percent_stands_and_tells_its_step() {
    for cell in CELLS {
        let hm = terrain(cell, |_, y| 0.15 * y);
        let m = house(0.5, vec![south(0.2)]);
        let at = middle(cell);
        let mut all = Ground::new(&hm, &free(&hm));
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
fn a_house_at_the_map_edge_does_not_panic() {
    for cell in CELLS {
        let mut hm = terrain(cell, |x, _| 0.05 * x);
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

#[test]
fn check_tells_ground_inside_and_a_hanging_foundation() {
    let hm = terrain(4.0, |_, _| 10.0);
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
        let hm = terrain(cell, |x, _| 0.06 * x);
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
    terrain(cell, |x, y| {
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
    ) {
        let cell = if coarse { 16.0 } else { 4.0 };
        let hm = waves(cell, shape);
        let fixed = fixed_where(&hm, |x, y| x + y > fixed_from && x + y < fixed_from + 20.0);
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
