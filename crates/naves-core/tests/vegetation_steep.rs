// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Woods on slopes up to 60 degrees (mountain forest design 3).

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "test code and helpers; failing loudly is the point, the numbers are tiny"
)]

use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::GeneratedObject;
use naves_core::project::{FillForm, FillSetting, Project, TreeCoverFile};
use naves_core::surround::Surroundings;
use naves_core::treecover::TreeCover;
use naves_core::vegetation::measured::MeasuredCover;
use naves_formats::osm::OsmData;

#[path = "common/veg.rs"]
mod veg;

use veg::{Veg, project};

/// Land cover code of trees.
const TREES: u8 = 10;
const CELL_M: f64 = 1000.0 / 256.0;
/// The ground rises over this many cells and falls over as many.
const RUN: u32 = 32;

/// Ground of ridges and valleys whose sides all have the slope `deg`, far below the tree line.
fn sides(deg: f64) -> Heightmap {
    let rise = CELL_M * deg.to_radians().tan();
    Heightmap {
        size: 256,
        cell_m: CELL_M as f32,
        h: (0..256 * 256)
            .map(|i| {
                let along = i % 256 % (2 * RUN);
                (400.0 + rise * f64::from(along.min(2 * RUN - along))) as f32
            })
            .collect(),
    }
}

fn woods(p: Project, deg: f64) -> Veg {
    Veg::new(
        p,
        Some(&|_, _| TREES),
        OsmData::default(),
        Surroundings::default(),
        sides(deg),
    )
}

/// The plants of the fills named `name` that stand on the sides, at least a cell from the ridges and the valleys.
fn on_the_sides<'a>(plants: &'a [GeneratedObject], name: &str) -> Vec<&'a GeneratedObject> {
    plants
        .iter()
        .filter(|o| o.id.feature.split(':').next() == Some(name))
        .filter(|o| {
            let part = (o.x / CELL_M).rem_euclid(f64::from(RUN));
            (1.0..f64::from(RUN) - 1.0).contains(&part)
        })
        .collect()
}

fn all(v: &Veg) -> Vec<GeneratedObject> {
    v.run(0.0, 0.0, 999.0, 999.0)
}

#[test]
fn a_wood_thins_out_from_40_to_60_degrees() {
    let count = |deg: f64| {
        let plants = all(&woods(project(), deg));
        ["forest", "undergrowth"].map(|name| on_the_sides(&plants, name).len() as f64)
    };
    let flat = count(0.0);
    assert!(flat[0] > 1000.0 && flat[1] > 500.0, "{flat:?}");
    for (deg, share) in [(38.0, 1.0), (50.0, 0.625), (58.0, 0.325)] {
        for (found, flat) in count(deg).into_iter().zip(flat) {
            let found = found / flat;
            assert!((found - share).abs() < 0.12, "{found} at {deg} degrees");
        }
    }
    assert_eq!(count(62.0), [0.0, 0.0]);
}

#[test]
fn the_edge_of_a_wood_reaches_as_far() {
    let edge = |deg: f64| {
        // (the edge: forest in the south only)
        let v = Veg::new(
            project(),
            Some(&|_, y| if y < 500.0 { TREES } else { 30 }),
            OsmData::default(),
            Surroundings::default(),
            sides(deg),
        );
        on_the_sides(&all(&v), "forest_edge").len()
    };
    assert!(edge(50.0) > 50, "{}", edge(50.0));
    assert_eq!(edge(62.0), 0);
}

#[test]
fn no_big_tree_stands_above_45_degrees() {
    let big = |deg: f64| {
        let v = woods(project(), deg);
        let plants = all(&v);
        let trees = on_the_sides(&plants, "forest");
        let big = trees.iter().filter(|o| v.tag(o).size == 3).count();
        (big, trees.len())
    };
    let (flat, steep) = (big(44.0), big(46.0));
    assert!(flat.0 * 10 > flat.1, "{flat:?}");
    assert_eq!(steep.0, 0);
    assert!(steep.1 > 500, "{steep:?}");
}

#[test]
fn the_measured_cover_alone_decides_on_a_steep_slope() {
    let trees = |deg: f64| {
        let mut v = woods(project(), deg);
        v.p.sources.tree_cover = vec![TreeCoverFile {
            path: "cover.tif".into(),
            attribution: "test".into(),
            licence: "CC0".into(),
            non_commercial: false,
            low_growth: false,
        }];
        let window = MapGeo::new(&v.p).unwrap().window(0.0).unwrap();
        let cover = TreeCover::from_fns(vec![(false, Box::new(|_, _| 60))], window, 0.000_02);
        v.measured = Some(MeasuredCover::new(&v.p, &cover, &v.forest).unwrap());
        on_the_sides(&all(&v), "forest").len() as f64
    };
    // (both without big trees)
    let (gentle, steep) = (trees(46.0), trees(58.0));
    assert!(steep > 0.9 * gentle, "{steep} of {gentle}");
    assert!(trees(62.0) < 1.0);
}

#[test]
fn a_fill_of_the_project_keeps_its_own_limits() {
    let mut p = project();
    p.fills = vec![FillSetting {
        id: "forest".to_owned(),
        form: FillForm::Tree,
        spacing_m: 4.0,
        density_per_ha: 200.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (0.9, 1.1),
        tilt_deg: 0.0,
        models: std::collections::BTreeMap::new(),
    }];
    assert!(on_the_sides(&all(&woods(p.clone(), 44.0)), "forest").len() > 200);
    assert_eq!(on_the_sides(&all(&woods(p, 46.0)), "forest").len(), 0);
}
