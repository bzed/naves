// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What looks wrong beside the water that is laid (`naves_core::water::beside`): the edges of a lake that hang.

use naves_core::corridor::Pt;
use naves_core::water::beside::hanging_edges;
use naves_core::water::wet::WaterSheet;

/// A level sheet of the water `w` around `centre`.
fn sheet(centre: Pt, half: Pt, surface_m: f64) -> WaterSheet {
    WaterSheet {
        water: "w".to_string(),
        centre,
        along: (1.0, 0.0),
        half_length_m: half.0,
        half_width_m: half.1,
        surface_m,
        slope: 0.0,
    }
}

#[test]
fn an_edge_of_a_lake_hangs_where_no_ground_and_no_other_water_meets_it() {
    // ground at the water's height but for the east, where it falls away by 1 in 2
    let ground = |p: Pt| {
        if p.0 > 100.0 {
            100.0 - (p.0 - 100.0) / 2.0
        } else {
            100.1
        }
    };
    let is_lake = |water: &str| water == "w";
    let square = |x: f64| sheet((x, 100.0), (5.0, 5.0), 100.0);
    assert_eq!(hanging_edges(&[square(90.0)], &is_lake, &ground), []);
    let found = hanging_edges(&[square(97.0)], &is_lake, &ground);
    // the whole east side at 1 m, and what of the other two lies past x = 100.1 (the ground 5 cm down)
    assert!((found[0].hang_m - 1.0).abs() < 1e-6, "{found:?}");
    let metres: f64 = found.iter().map(|edge| edge.length_m).sum();
    assert!((metres - 13.8).abs() < 1.6, "{metres}: {found:?}");
    // a square beside it takes the edge over, a lower one does not
    let found = hanging_edges(&[square(97.0), square(106.0)], &is_lake, &ground);
    assert!(
        found
            .iter()
            .all(|edge| (edge.at.0 - 102.0).abs() > 0.1 || (edge.at.1 - 100.0).abs() > 4.9),
        "{found:?}"
    );
    let mut low = square(106.0);
    low.surface_m = 99.0;
    let found = hanging_edges(&[square(97.0), low], &is_lake, &ground);
    assert!(
        found.iter().any(|edge| (edge.at.0 - 102.0).abs() < 0.1),
        "{found:?}"
    );
    // a reach's sheet is no lake, and ground that is no number is none
    assert_eq!(hanging_edges(&[square(97.0)], &|_| false, &ground), []);
    assert_eq!(hanging_edges(&[square(97.0)], &is_lake, &|_| f64::NAN), []);
}
