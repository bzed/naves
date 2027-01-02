// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The numbers of the crosses, the `crosses` section of `build/report.json` (issue #140).

use serde::Serialize;

/// What the crosses of a map came to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct CrossReport {
    /// The summits' crosses that OpenStreetMap shows: a `summit:cross=yes` or a `man_made=cross` at the summit.
    pub summit_shown: usize,
    /// The summits' crosses that the data does not show: put there because crosses are common in the data of the
    /// map and the summit is prominent.
    pub summit_assumed: usize,
    /// The `historic=wayside_cross` built.
    pub wayside_cross: usize,
    /// The `historic=wayside_shrine` built.
    pub wayside_shrine: usize,
    /// The places that no cross could stand on, or that are too far from the road to step beside it.
    pub left_out: usize,
    /// The stones at the feet of the crosses.
    pub stones: usize,
}

impl CrossReport {
    /// Whether the stage placed nothing at all: the build then has no `crosses` section, as a build without the stage.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.summit_shown == 0
            && self.summit_assumed == 0
            && self.wayside_cross == 0
            && self.wayside_shrine == 0
            && self.left_out == 0
            && self.stones == 0
    }
}
