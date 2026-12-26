// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! No row of small islands stands between two waters of a river.

use naves_core::heightmap::Heightmap;
use naves_core::water::islands::dig_islands;
use naves_core::water::wet::WaterSheet;

/// Two troughs of 98 m along y with a ridge of one vertex at x = 100 between them, `ridge` metres high.
fn ground(ridge: f32) -> Heightmap {
    let h = (0..51 * 51)
        .map(|k| match k % 51 {
            25 => ridge,
            20..=30 => 98.0,
            _ => 104.0,
        })
        .collect();
    Heightmap {
        size: 51,
        cell_m: 4.0,
        h,
    }
}

fn sheet(x: f64, half_width: f64, surface: f64) -> WaterSheet {
    WaterSheet {
        water: "1#0".to_owned(),
        centre: (x, 100.0),
        along: (0.0, 1.0),
        half_length_m: 60.0,
        half_width_m: half_width,
        surface_m: surface,
        slope: 0.0,
        bank: 0.0,
    }
}

#[test]
fn thin_land_between_two_waters_is_dug_under_the_lower_one() {
    // the sheets overlap over the ridge
    let sheets = [sheet(88.0, 14.0, 100.0), sheet(112.0, 14.0, 99.95)];
    let mut map = ground(100.7);
    let dug = dig_islands(&mut map, &sheets, &|_, _| false);
    assert!(dug.len() > 20, "{dug:?}");
    assert!((f64::from(map.at(25, 25)) - 99.65).abs() < 1e-3);
    assert_eq!(
        map.at(24, 25),
        ground(100.7).at(24, 25),
        "nothing else moves"
    );
}

#[test]
fn a_bank_a_road_and_land_that_hides_an_edge_stay() {
    let over = [sheet(88.0, 14.0, 100.0), sheet(112.0, 14.0, 100.0)];
    // the edge of the upper water, 0.8 m over the lower one, lies in the ridge
    let step = [sheet(88.0, 12.0, 100.0), sheet(112.0, 14.0, 99.2)];
    // neither water reaches into the ridge
    let short = [sheet(88.0, 10.0, 100.0), sheet(112.0, 10.0, 100.0)];
    for (name, ridge, sheets, held) in [
        ("a bank", 102.0, &over, false),
        ("a road", 100.7, &over, true),
        ("a step", 100.7, &step, false),
        ("no water", 100.7, &short, false),
    ] {
        let mut map = ground(ridge);
        assert!(
            dig_islands(&mut map, sheets, &|_, _| held).is_empty(),
            "{name}"
        );
        assert_eq!(map, ground(ridge), "{name}");
    }
}
