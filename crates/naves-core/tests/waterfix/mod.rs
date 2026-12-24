// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shared fixtures of the water piece tests (`water_lakes.rs`, `water_reaches.rs`): a grid, a lake or a reach laid by hand, and
//! a catalog of the game's water models at their real sizes.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helper code shared by test binaries that each use part of it"
)]

use std::collections::BTreeMap;

use naves_core::catalog::PieceCatalog;
use naves_core::catalog::testing::{WATER_PREFIX, synthetic_models};
use naves_core::corridor::{Channel, Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::water::levels::{Levels, water_levels};
use naves_core::water::network::{FlowNetwork, Lake, Reach};
use naves_formats::odol::OdolModel;

/// A grid of `across_m` metres at `cell_m` metres whose ground is `f(x, y)`.
pub fn grid(cell_m: f64, across_m: f64, f: impl Fn(f64, f64) -> f64) -> Heightmap {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a test grid"
    )]
    let size = (across_m / cell_m).round() as u32 + 1;
    let mut h = Vec::with_capacity(usize::try_from(size).unwrap_or_default().pow(2));
    for row in 0..size {
        for col in 0..size {
            #[expect(clippy::cast_possible_truncation, reason = "heights are stored as f32")]
            h.push(f(f64::from(col) * cell_m, f64::from(row) * cell_m) as f32);
        }
    }
    #[expect(clippy::cast_possible_truncation, reason = "cells are stored as f32")]
    let cell = cell_m as f32;
    Heightmap {
        size,
        cell_m: cell,
        h,
    }
}

/// A closed ring around `outline` (the first point is repeated at the end if it is not already).
pub fn closed(mut outline: Vec<Pt>) -> Vec<Pt> {
    if let Some(&first) = outline.first()
        && outline.last() != Some(&first)
    {
        outline.push(first);
    }
    outline
}

/// A lake with `outline` and no islands.
pub fn lake_of(id: &str, outline: Vec<Pt>) -> Lake {
    let ring = closed(outline);
    Lake {
        id: id.to_string(),
        outline: ring.clone(),
        level_from: vec![ring],
        holes: Vec::new(),
        intermittent: false,
    }
}

/// A rectangle of `length` by `width` metres around `centre`, its long side turned by `degrees` from the x axis.
pub fn rectangle(centre: Pt, length: f64, width: f64, degrees: f64) -> Vec<Pt> {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [
        (-length / 2.0, -width / 2.0),
        (length / 2.0, -width / 2.0),
        (length / 2.0, width / 2.0),
        (-length / 2.0, width / 2.0),
    ]
    .iter()
    .map(|&(x, y)| (centre.0 + x * cos - y * sin, centre.1 + x * sin + y * cos))
    .collect()
}

/// An L shape: a leg of `length` by `width` metres and a second one at its end, turned by `degrees`.
pub fn l_shape(centre: Pt, length: f64, width: f64, degrees: f64) -> Vec<Pt> {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (l, w) = (length / 2.0, width);
    [
        (-l, 0.0),
        (l, 0.0),
        (l, l * 2.0 / 1.5),
        (l - w, l * 2.0 / 1.5),
        (l - w, w),
        (-l, w),
    ]
    .iter()
    .map(|&(x, y)| (centre.0 + x * cos - y * sin, centre.1 + x * sin + y * cos))
    .collect()
}

/// A ring of `n` points of `radius` metres around `centre`.
pub fn circle(centre: Pt, radius: f64, n: u32) -> Vec<Pt> {
    (0..n)
        .map(|i| {
            let a = f64::from(i) / f64::from(n) * std::f64::consts::TAU;
            (centre.0 + radius * a.cos(), centre.1 + radius * a.sin())
        })
        .collect()
}

/// The network of `lakes` and no reach.
pub fn lakes_net(lakes: Vec<Lake>) -> FlowNetwork {
    FlowNetwork {
        reaches: Vec::new(),
        lakes,
        confluences: Vec::new(),
    }
}

/// The levels of `net` on `base`.
pub fn levels_of(net: &FlowNetwork, base: &Heightmap) -> Levels {
    water_levels(net, base).0
}

/// A model whose bounding box spans `x` by `z` metres around its origin.
pub fn boxed(x: f32, z: f32) -> OdolModel {
    OdolModel {
        version: 56,
        bbox_min: [-x / 2.0, -0.07, -z / 2.0],
        bbox_max: [x / 2.0, 0.07, z / 2.0],
        centre: [0.0; 3],
        memory: BTreeMap::new(),
        properties: BTreeMap::new(),
        geometry: None,
        geometry_faces: Vec::new(),
        geometry_faces_error: None,
        roadway: Vec::new(),
    }
}

/// The catalog of the synthetic road models and the water models `water`.
pub fn catalog_with(water: &[(&str, OdolModel)]) -> PieceCatalog {
    let mut models = synthetic_models();
    models.retain(|path, _| !path.starts_with(WATER_PREFIX));
    for (name, m) in water {
        models.insert(format!("dz\\water\\{name}.p3d"), m.clone());
    }
    PieceCatalog::from_models(&models).unwrap()
}

/// The water models of the game at their real sizes.
pub fn water_catalog() -> PieceCatalog {
    catalog_with(&[
        ("streams\\river_24_24", boxed(24.0, 24.0)),
        ("streams\\river_24_12", boxed(24.0, 12.0)),
        ("streams\\river_24_6", boxed(24.0, 6.0)),
        ("streams\\stream_14_24", boxed(14.0, 24.0)),
        ("streams\\stream_14_12", boxed(14.0, 12.0)),
        ("streams\\stream_14_6", boxed(14.0, 6.0)),
        ("streambed\\misc\\stones_sand_bar", boxed(1.0, 1.0)),
        ("ponds\\lake_50x50", boxed(52.0, 52.0)),
    ])
}

/// A catalog with no water model at all.
pub fn dry_catalog() -> PieceCatalog {
    catalog_with(&[])
}

/// One reach of `class` with the bed `bed_m` wide along `points`, and the network it is the only water of.
pub fn one_reach(id: &str, class: WaterClass, bed_m: f64, points: Vec<Pt>) -> FlowNetwork {
    let reach = Reach {
        id: id.to_string(),
        class,
        points,
        channel: Channel::of(class, Some(bed_m)),
        nodes: [1, 2],
        in_area: false,
        downstream: None,
        steps: Vec::new(),
        culverts: Vec::new(),
        cut: false,
    };
    FlowNetwork {
        reaches: vec![reach],
        lakes: Vec::new(),
        confluences: Vec::new(),
    }
}

/// A line of `length` metres from `start`, each segment turned by the heading in `turns` (degrees, absolute).
pub fn bent_line(start: Pt, turns: &[f64], length: f64) -> Vec<Pt> {
    let mut points = vec![start];
    let mut at = start;
    for turn in turns {
        let heading = turn.to_radians();
        at = (at.0 + heading.sin() * length, at.1 + heading.cos() * length);
        points.push(at);
    }
    points
}
