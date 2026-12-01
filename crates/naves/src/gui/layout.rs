// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How the window gives way when it gets small: the chat panel beside its neighbour or in its slot, the dock
//! folds first, then the left panel. The map stays.

use eframe::egui::Vec2;

use super::{LEFT_STRIP_WIDTH, RIGHT_WIDTH, SETTINGS_WIDTH, rail};

/// Below this height the dock shows only its tab row.
const DOCK_FOLDS_BELOW: f32 = 560.0;
/// Below this width the left panel is a thin strip (left 300 + rail 56 + right 230 + 300 of map, rounded).
const LEFT_FOLDS_BELOW: f32 = 900.0;
/// The least the map gets while there is room to share a slot (spec 5.6).
pub const MAP_MIN_WIDTH: f32 = 360.0;

/// What is folded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fold {
    /// The bottom dock shows only its tabs.
    pub dock: bool,
    /// The left panel is a strip.
    pub left: bool,
}

/// What folds in a window of this size.
#[must_use]
pub fn fold_for(window: Vec2) -> Fold {
    Fold {
        dock: window.y < DOCK_FOLDS_BELOW,
        left: window.x < LEFT_FOLDS_BELOW,
    }
}

/// Where the chat panel stands. Spec 5.6: it is a side panel, and in a narrow window it takes the place of the
/// panel of its side, with two tabs, instead of standing beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Beside the panel of its side; the map keeps at least [`MAP_MIN_WIDTH`].
    Beside,
    /// In the place of the panel of its side, which then has two tabs.
    Shared,
}

/// The width of the left panel, or of the strip it folds to.
fn left_width(left_folded: bool) -> f32 {
    if left_folded {
        LEFT_STRIP_WIDTH
    } else {
        SETTINGS_WIDTH
    }
}

/// Whether the chat panel gets its own place beside the panel of its side, or shares that place with it.
///
/// The rail is counted even where the level has no tools: this is the worst case, so that the map cannot get
/// narrower than [`MAP_MIN_WIDTH`] by a level that has nothing in the rail.
#[must_use]
pub fn slot_for(window_width: f32, left_folded: bool, panel_width: f32) -> Slot {
    let room =
        window_width - left_width(left_folded) - rail::RAIL_WIDTH - RIGHT_WIDTH - panel_width;
    if room < MAP_MIN_WIDTH {
        Slot::Shared
    } else {
        Slot::Beside
    }
}

/// The width of the place the chat shares with the panel of its side, held so that the map keeps
/// [`MAP_MIN_WIDTH`]; never wider than the chat asked for, and never narrower than the narrowest panel.
#[must_use]
pub fn shared_width(window_width: f32, left_folded: bool, panel_width: f32) -> f32 {
    let room = window_width - left_width(left_folded) - rail::RAIL_WIDTH - MAP_MIN_WIDTH;
    panel_width.min(room.max(RIGHT_WIDTH))
}

#[cfg(test)]
mod tests {
    use naves_core::prefs::PANEL_WIDTH;

    use super::*;

    #[test]
    fn slot_for_keeps_the_map_wide() {
        // 1600 - 300 - 56 - 230 - 400 = 614 left for the map
        assert_eq!(slot_for(1600.0, false, 400.0), Slot::Beside);
        // 1300 - 300 - 56 - 230 - 400 = 314: too little, so the slot is shared
        assert_eq!(slot_for(1300.0, false, 400.0), Slot::Shared);
        // the same window with a narrower panel leaves 394
        assert_eq!(slot_for(1300.0, false, PANEL_WIDTH.0), Slot::Beside);
        // folded left: 880 - 22 - 56 - 230 - 320 = 252
        assert_eq!(slot_for(880.0, true, PANEL_WIDTH.0), Slot::Shared);
    }

    #[test]
    fn shared_width_leaves_the_map_360() {
        // 1100 - 300 - 56 - 360 = 384: the chat gets what it asked for below that
        assert!((shared_width(1100.0, false, 400.0) - 384.0).abs() < 1e-3);
        // 900 - 300 - 56 - 360 = 184: never narrower than the stack
        assert!((shared_width(900.0, false, 400.0) - RIGHT_WIDTH).abs() < 1e-3);
        // a wide window lets the chat have its width
        assert!((shared_width(1600.0, false, 400.0) - 400.0).abs() < 1e-3);
    }
}
