// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Power lines: poles and wires of the game's models, placed on the map from OpenStreetMap lines (design 5).

pub mod clearance;
pub mod lines;
pub mod models;
pub mod poles;
pub mod wires;

/// Whether the power line stage runs in a build. Off until the maintainer has seen it in the game (design 5.1).
pub const POWER_ENABLED: bool = false;

/// The preset of the ids of poles and wires (`power/...`).
pub const POWER_PRESET: &str = "power";

/// The class of a line, which decides the models and the span rules (design 5.2, 5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LineClass {
    /// A `minor_line`: wooden poles, one piece per span up to 126 m.
    Minor,
    /// A `line` of high voltage: one piece up to 100 m, a chain on a curve beyond.
    High,
}
