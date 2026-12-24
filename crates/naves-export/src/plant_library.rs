// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Náves' own plant models (plant models design 5): where they are in the game, their size and how they follow the
//! slope.

/// How a plant follows the slope: this share of it, up to `max_deg`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlopeRule {
    /// The part of the slope angle that the plant turns by, 0 to 1.
    pub share: f64,
    /// The most it turns, in degrees.
    pub max_deg: f64,
}

/// One model of the library.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LibraryModel {
    /// The model as the game names it: lower case, backslashes.
    pub path: &'static str,
    /// The lower corner of the bounding box (the y axis points up).
    pub bbox_min: [f32; 3],
    /// The upper corner of the bounding box.
    pub bbox_max: [f32; 3],
    /// How the plant follows the slope.
    pub slope: SlopeRule,
}

/// The models of the library.
// The boxes are the design sizes; Task 1 of the library plan replaces them with those of the built models.
pub const LIBRARY: [LibraryModel; 2] = [
    LibraryModel {
        path: "naves\\plants\\pinus_mugo\\b_pinusmugo_flat.p3d",
        bbox_min: [-1.5, -0.3, -1.5],
        bbox_max: [1.5, 1.0, 1.5],
        slope: SlopeRule {
            share: 1.0,
            max_deg: 35.0,
        },
    },
    LibraryModel {
        path: "naves\\plants\\pinus_mugo\\b_pinusmugo_full.p3d",
        bbox_min: [-1.75, -0.3, -1.75],
        bbox_max: [1.75, 2.5, 1.75],
        slope: SlopeRule {
            share: 0.5,
            max_deg: 15.0,
        },
    },
];

/// The model of the library that `path` names, in any case, with `/` or `\`.
#[must_use]
pub fn library_model(path: &str) -> Option<&'static LibraryModel> {
    let named = |own: &str| {
        own.len() == path.len()
            && own
                .bytes()
                .zip(path.bytes())
                .all(|(own, b)| own.eq_ignore_ascii_case(&if b == b'/' { b'\\' } else { b }))
    };
    LIBRARY.iter().find(|m| named(m.path))
}
