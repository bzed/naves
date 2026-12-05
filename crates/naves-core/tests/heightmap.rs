// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Projection and heightmap generation from a (synthetic) DEM.

#![expect(
    clippy::cast_possible_truncation,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::dem::Dem;
use naves_core::heightmap::{Heightmap, HeightmapError, build_heightmap};
use naves_core::project::Project;
use naves_core::projection::LocalProjection;

const LAT: f64 = 47.585;
const LON: f64 = 12.965;

fn project() -> Project {
    let mut p = Project::new("t", LAT, LON, 2000.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.scale.height = 1.0;
    p
}

/// A DEM that covers the project area with a margin, sampled every 0.0005 degrees.
fn dem(f: impl Fn(f64, f64) -> f32) -> Dem {
    Dem::from_fn(LON - 0.05, LAT - 0.05, LON + 0.05, LAT + 0.05, 0.0005, f)
}

#[test]
fn projection_roundtrip() {
    let p = LocalProjection::for_center(LAT, LON).unwrap();
    let (e, n) = p.to_utm(LAT, LON).unwrap();
    let (la, lo) = p.to_geo(e, n).unwrap();
    assert!((la - LAT).abs() < 1e-7 && (lo - LON).abs() < 1e-7);
}

#[test]
fn utm_zone_follows_the_centre() {
    // 12.965 E is in zone 33 (12-18 E): easting is around 300 km west of the central meridian 15 E
    let (e, _) = LocalProjection::for_center(LAT, LON)
        .unwrap()
        .to_utm(LAT, LON)
        .unwrap();
    assert!(
        (e - 500_000.0).abs() > 100_000.0 && (e - 500_000.0) < 0.0,
        "{e}"
    );
    // the southern hemisphere has a false northing
    let (_, n) = LocalProjection::for_center(-33.9, 18.4)
        .unwrap()
        .to_utm(-33.9, 18.4)
        .unwrap();
    assert!(n > 5_000_000.0, "{n}");
}

#[test]
fn height_scale_applies() {
    let mut p = project();
    p.scale.height = 0.5;
    let hm = build_heightmap(&p, &dem(|_, _| 1000.0)).unwrap();
    assert_eq!(hm.h.len(), 256 * 256);
    assert!(hm.h.iter().all(|&h| (h - 500.0).abs() < 1e-3));
    assert_eq!(hm.min_max().0.to_bits(), hm.min_max().1.to_bits());
}

#[test]
fn horizontal_scale_stretches() {
    // DEM = easting in UTM metres relative to the centre: one metre of height per real metre east.
    let proj = LocalProjection::for_center(LAT, LON).unwrap();
    let (e0, _) = proj.to_utm(LAT, LON).unwrap();
    let hm = build_heightmap(
        &project(),
        &dem(move |lat, lon| (proj.to_utm(lat, lon).unwrap().0 - e0) as f32),
    )
    .unwrap();
    // map cell is 1000 m / 256 = 3.906 m, real cell = cell / 0.5 horizontal
    let real_cell = f64::from(hm.cell_m) / 0.5;
    let step = f64::from(hm.at(101, 50) - hm.at(100, 50));
    assert!((step - real_cell).abs() < 0.05, "{step} vs {real_cell}");
}

#[test]
fn cell_size_matches_project() {
    let p = project();
    let hm = build_heightmap(&p, &dem(|_, _| 1.0)).unwrap();
    assert_eq!(hm.size, 256);
    assert!((f64::from(hm.cell_m) - p.terrain_cell_m()).abs() < 1e-4);
}

#[test]
fn south_row_first() {
    let hm = build_heightmap(&project(), &dem(|lat, _| ((lat - LAT) * 10_000.0) as f32)).unwrap();
    assert!(hm.at(10, 0) < hm.at(10, 255));
    let (min, max) = hm.min_max();
    assert!(min < 0.0 && max > 0.0);
}

#[test]
fn missing_coverage_is_error() {
    // only the western half: the map centre is at LON, so everything east of it is missing
    let west_only = Dem::from_fn(LON - 0.05, LAT - 0.05, LON, LAT + 0.05, 0.0005, |_, _| 1.0);
    match build_heightmap(&project(), &west_only) {
        Err(HeightmapError::MissingDem { lat, lon }) => {
            assert!((lat - LAT).abs() < 0.05 && lon >= LON - 1e-6, "{lat},{lon}");
        }
        other => panic!("expected MissingDem, got {other:?}"),
    }
}

#[test]
fn nan_in_the_dem_is_an_error_not_a_hole() {
    let nan_dem = dem(|_, lon| if lon > LON { f32::NAN } else { 1.0 });
    assert!(matches!(
        build_heightmap(&project(), &nan_dem),
        Err(HeightmapError::MissingDem { .. })
    ));
}

#[test]
fn sample_interpolates_and_reports_the_gradient() {
    // heights rise 2 m per 4 m eastwards and 1 m per 4 m northwards
    let h: Vec<f32> = (0..8_u8)
        .flat_map(|row| (0..8_u8).map(move |col| f32::from(col) * 2.0 + f32::from(row)))
        .collect();
    let hm = Heightmap {
        size: 8,
        cell_m: 4.0,
        h,
    };
    assert!((hm.sample(8.0, 4.0).height - hm.at(2, 1)).abs() < 1e-5);
    let mid = hm.sample(6.0, 2.0);
    assert!((mid.height - 3.5).abs() < 1e-5, "{mid:?}");
    assert!(
        (mid.dz_dx - 0.5).abs() < 1e-5 && (mid.dz_dy - 0.25).abs() < 1e-5,
        "{mid:?}"
    );
    // outside the grid the edge value is held
    assert!((hm.sample(-100.0, -100.0).height - hm.at(0, 0)).abs() < 1e-5);
    assert!((hm.sample(1e6, 1e6).height - hm.at(7, 7)).abs() < 1e-5);
}

/// One xorshift64 step, seeded by the caller: a fixed sequence, no dependency.
fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

/// The saddle of `docs/formats/terrain-cell.md`: one 4 m cell whose corners are (0, 2, 0, 2) m, so that the
/// bilinear centre is 1.0 m and the game's split gives 2.0 m.
fn splitting_map() -> Heightmap {
    Heightmap {
        size: 2,
        cell_m: 4.0,
        h: vec![0.0, 2.0, 2.0, 0.0],
    }
}

#[test]
fn sample_game_follows_the_measured_split() {
    let hm = splitting_map();
    // the centre of the cell: the line north-west to south-east holds 2.0 m, the other diagonal 0.0 m
    let centre = hm.sample_game(2.0, 2.0);
    assert!((centre - 2.0).abs() < 1e-5, "{centre}");
    // bilinear would give the mean of the corners
    assert!((hm.sample(2.0, 2.0).height - 1.0).abs() < 1e-5);
    // south-west triangle: two thirds h10 and h01, no weight on h00
    let low = hm.sample_game(1.0, 1.0);
    assert!((low - 1.0).abs() < 1e-5, "{low}");
    // north-east triangle: half h11 (0 m), a quarter each h01 and h10
    let high = hm.sample_game(3.0, 3.0);
    assert!((high - 1.0).abs() < 1e-5, "{high}");
    // on the diagonal itself the value is h01 and h10 only, and the weight of h00 is gone
    let edge = hm.sample_game(3.0, 1.0);
    assert!((edge - 2.0).abs() < 1e-5, "{edge}");
}

#[test]
fn game_weights_sum_to_one_and_reproduce_sample_game() {
    let size = 16;
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let h: Vec<f32> = (0..size * size)
        .map(|_| f32::from(u16::try_from(xorshift64(&mut seed) >> 48).unwrap_or(0)) / 64.0)
        .collect();
    let hm = Heightmap {
        size: 16,
        cell_m: 4.0,
        h: h.clone(),
    };
    let extent = 64.0;
    for _ in 0..1000 {
        // 65536 / 64 m: one step per millimetre, a point inside the map
        let x =
            f64::from(u16::try_from(xorshift64(&mut seed) >> 48).unwrap_or(0)) * extent / 65536.0;
        let y =
            f64::from(u16::try_from(xorshift64(&mut seed) >> 48).unwrap_or(0)) * extent / 65536.0;
        let weights = hm.game_weights(x, y);
        assert_eq!(weights.len(), 3, "at {x},{y}");
        let sum: f64 = weights.iter().map(|&(_, w)| w).sum();
        assert!((sum - 1.0).abs() < 1e-12, "{sum} at {x},{y}");
        let mut height = 0.0;
        for &(index, weight) in &weights {
            assert!(index < h.len(), "{index} at {x},{y}");
            height += weight * f64::from(h.get(index).copied().unwrap_or(f32::NAN));
        }
        let sampled = hm.sample_game(x, y);
        assert!(
            (height - sampled).abs() < 1e-9,
            "{height} vs {sampled} at {x},{y}"
        );
    }
}

#[test]
fn sample_game_clamps_outside_the_grid() {
    let size = 8_u32;
    let vertices = usize::try_from(size).unwrap_or(0) * usize::try_from(size).unwrap_or(0);
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let hm = Heightmap {
        size,
        cell_m: 4.0,
        h: (0..vertices)
            .map(|_| f32::from(u16::try_from(xorshift64(&mut seed) >> 48).unwrap_or(0)) / 64.0)
            .collect(),
    };
    for (x, y) in [(-10.0, -10.0), (1e6, 1e6), (-5.0, 30.0)] {
        let game = hm.sample_game(x, y);
        let bilinear = hm.sample(x, y).height;
        assert!(
            (game - f64::from(bilinear)).abs() < 1e-5,
            "{game} vs {bilinear} at {x},{y}"
        );
    }
}
