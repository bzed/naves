// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The default bands are Europe's: the rough outline of the continent and the warnings of a map they do not fit.

use naves_core::heightmap::Heightmap;
use naves_core::project::{BandSetting, Project, TreeCoverFile};
use naves_core::vegetation::bands::{project_bands, tree_line_m};
use naves_core::vegetation::region::{self, in_europe};

/// The warnings of a map with the tree line of its bands.
fn map_warnings(p: &Project, hm: &Heightmap) -> Vec<String> {
    region::map_warnings(p, hm, tree_line_m(&project_bands(p)))
}

#[test]
fn the_outline_holds_europe_and_not_its_neighbours() {
    for (name, lat, lon) in [
        ("Berchtesgaden", 47.63, 13.0),
        ("Reykjavik", 64.15, -21.94),
        ("Dublin", 53.35, -6.26),
        ("Lisbon", 38.72, -9.14),
        ("Athens", 37.98, 23.73),
        ("Moscow", 55.75, 37.62),
        ("Rhodes", 36.44, 28.22),
        ("Samos", 37.75, 26.98),
        ("Lesbos", 39.11, 26.55),
        ("Istanbul, European side", 41.01, 28.97),
        ("Istanbul, Asian side", 40.99, 29.03),
    ] {
        assert!(in_europe(lat, lon), "{name}");
    }
    for (name, lat, lon) in [
        ("Denver", 39.74, -104.99),
        ("Tunis", 36.81, 10.18),
        ("Ankara", 39.93, 32.86),
        ("Tokyo", 35.68, 139.69),
        ("Nuuk", 64.18, -51.72),
        ("Madeira", 32.75, -16.96),
        ("Azores", 37.74, -25.67),
        ("Canaries", 28.29, -16.63),
    ] {
        assert!(!in_europe(lat, lon), "{name}");
    }
    assert!(!in_europe(f64::NAN, 13.0) && !in_europe(47.0, f64::INFINITY));
}

/// A flat map of 100 by 100 m at `real_m` (height scale 1).
fn ground(real_m: f32) -> Heightmap {
    Heightmap {
        size: 16,
        cell_m: 100.0 / 16.0,
        h: vec![real_m; 256],
    }
}

fn project(lat: f64, lon: f64) -> Project {
    let mut p = Project::new("t", lat, lon, 2000.0);
    p.scale.height = 1.0;
    p
}

fn own_band(p: &mut Project) {
    p.vegetation.bands = vec![BandSetting {
        below_m: 3000.0,
        broadleaved: 0.0,
        density: 1.0,
        trees: [("picea".to_owned(), 1.0)].into(),
        bushes: std::collections::BTreeMap::new(),
    }];
}

#[test]
fn a_map_outside_europe_with_the_default_bands_is_warned() {
    let denver = map_warnings(&project(39.74, -104.99), &ground(1600.0));
    assert_eq!(denver.len(), 1, "{denver:?}");
    assert!(
        denver[0].contains("Europe") && denver[0].contains("[[vegetation.band]]"),
        "{denver:?}"
    );
    assert_eq!(
        map_warnings(&project(47.63, 13.0), &ground(600.0)),
        Vec::<String>::new()
    );
    let mut own = project(39.74, -104.99);
    own_band(&mut own);
    assert_eq!(map_warnings(&own, &ground(1600.0)), Vec::<String>::new());
}

#[test]
fn a_tree_line_from_the_drawn_wood_counts_for_a_high_map() {
    // the map lies above the 2000 m of the profile, but the wood that it draws reaches 2400 m
    let p = project(47.63, 13.0);
    let mut hm = ground(2800.0);
    hm.h[17] = 2100.0;
    assert_eq!(
        region::map_warnings(&p, &hm, Some(2400.0)),
        Vec::<String>::new()
    );
    assert_eq!(region::map_warnings(&p, &hm, Some(2000.0)).len(), 1);
}

#[test]
fn a_map_wholly_above_the_tree_line_without_data_is_warned() {
    let p = project(47.63, 13.0);
    let high = map_warnings(&p, &ground(2400.0));
    assert_eq!(high.len(), 1, "{high:?}");
    assert!(
        high[0].contains("above the tree line (2000 m), so little or no forest grows")
            && high[0].contains("naves treecover fetch"),
        "{high:?}"
    );
    // own bands: the project's to change, more data would not move them
    let mut own = p.clone();
    own_band(&mut own);
    let above_own = map_warnings(&own, &ground(3200.0));
    assert_eq!(above_own.len(), 1, "{above_own:?}");
    assert!(
        above_own[0].contains("[[vegetation.band]]") && !above_own[0].contains("treecover"),
        "{above_own:?}"
    );
    // the height is the real one
    let mut half = p.clone();
    half.scale.height = 0.5;
    assert_eq!(map_warnings(&half, &ground(1200.0)).len(), 1);
    // some ground below the line: none
    let mut hm = ground(2400.0);
    hm.h[17] = 1500.0;
    assert_eq!(map_warnings(&p, &hm), Vec::<String>::new());
    // with tree cover data the line can move
    let mut listed = p.clone();
    listed.sources.tree_cover = vec![TreeCoverFile {
        path: "cover.tif".into(),
        attribution: "test".into(),
        licence: "CC0".into(),
        non_commercial: false,
        low_growth: false,
    }];
    assert_eq!(map_warnings(&listed, &ground(2400.0)), Vec::<String>::new());
}
