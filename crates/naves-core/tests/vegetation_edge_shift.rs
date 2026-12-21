// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The noise that shifts the outline of the forest (design 9.9).

use naves_core::project::Scale;
use naves_core::vegetation::bands::{EDGE_SHIFT_REAL_M, edge_shift_real_m};

fn scale(h: f64) -> Scale {
    Scale {
        horizontal: h,
        height: 1.0,
    }
}

/// The shift of a line of places 1 m apart, on a map of the scale `h` (positions in map metres).
fn line(seed: u64, h: f64, n: u32) -> Vec<f64> {
    (0..n)
        .map(|i| edge_shift_real_m(seed, &scale(h), (f64::from(i) * h, 40.0 * h)))
        .collect()
}

#[test]
fn the_shift_stays_within_six_metres_and_moves_both_ways() {
    let values = line(7, 0.5, 4000);
    assert!(values.iter().all(|v| v.abs() <= EDGE_SHIFT_REAL_M));
    let (lo, hi) = values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
            (l.min(*v), h.max(*v))
        });
    assert!(lo < -2.0 && hi > 2.0, "{lo} to {hi}");
}

#[test]
fn the_shift_belongs_to_the_real_place_and_the_seed() {
    // half the scale, half the map metres: the same shift at the same real place
    let a = line(7, 0.5, 400);
    let b: Vec<f64> = (0..400)
        .map(|i| edge_shift_real_m(7, &scale(0.25), (f64::from(i) * 0.25, 40.0 * 0.25)))
        .collect();
    assert_eq!(a, b);
    assert_ne!(a, line(8, 0.5, 400));
    // a scale that is no use counts as 1, and the shift is finite
    for h in [0.0, f64::NAN, -1.0] {
        assert!(edge_shift_real_m(7, &scale(h), (10.0, 10.0)).is_finite());
    }
}
