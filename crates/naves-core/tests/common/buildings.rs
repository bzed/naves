// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The synthetic ground, surroundings and buildings that the building tests share.

#![allow(dead_code, reason = "each test file uses some of the helpers")]

use std::collections::BTreeMap;

use naves_core::buildings::{BuildingId, BuildingModel, Category, Shape, Site, Style};
use naves_core::flat::{Point, Rect};
use naves_core::heightmap::Heightmap;
use naves_core::surround::{KeepKind, KeptShape, Outline};

/// The side of the maps most of these tests use, in map metres.
pub const SIDE_M: f32 = 256.0;
/// East, as the `along` of a rectangle.
pub const EAST: Point = (1.0, 0.0);

/// Every tag of a list as a map.
pub fn tags_of(tags: &[(&str, &str)]) -> BTreeMap<String, String> {
    tags.iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A terrain of `size_m` a side at `cell` metres, with a height for every vertex.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "small whole numbers"
)]
pub fn terrain(size_m: f32, cell: f32, height: impl Fn(f64, f64) -> f64) -> Heightmap {
    let size = (size_m / cell) as u32 + 1;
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

/// A shape the roads or the water keep, for the surroundings of `place`.
pub fn kept(kind: KeepKind, outline: Outline) -> KeptShape {
    KeptShape {
        kind,
        outline,
        trees_m: 0.0,
        bushes_m: 0.0,
        crown_air_m: None,
        way: None,
    }
}

/// The building way `n` of `width` by `depth` metres around `at`, in map metres.
pub fn site(n: i64, at: Point, width: f64, depth: f64, tags: &[(&str, &str)]) -> Site {
    Site {
        id: BuildingId::Way(n),
        rect: Rect {
            centre: at,
            along: EAST,
            half: (width / 2.0, depth / 2.0),
        },
        long_m: width.max(depth),
        area_m2: width * depth,
        tags: tags_of(tags),
        around: None,
        farmyard: None,
        setting: naves_core::buildings::Setting::default(),
        inside: Vec::new(),
    }
}

/// A model of `width` by `depth` metres, one storey, anywhere at home, without loot and closed.
pub fn model(path: &str, category: Category, width: f64, depth: f64) -> BuildingModel {
    BuildingModel {
        path: path.to_string(),
        shape: Shape {
            rect: Rect {
                centre: (3.0, -2.0),
                along: (0.0, 1.0),
                half: (width / 2.0, depth / 2.0),
            },
            outline: Vec::new(),
            height: 6.0,
            depth: 0.0,
            floor: None,
            entrances: Vec::new(),
            enterable: false,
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
