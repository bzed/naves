// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The numbers of the rocks (design 5.8): per kind and ground, of the rocks that stand after the edits.

use serde::Serialize;

use super::edits::is_big;
use super::{RockGround, RockInput, ground_at};
use crate::objects::PlacedObject;

/// The rocks of one kind per ground (the rows of the table of design 5.8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct GroundCounts {
    /// All of them.
    pub total: usize,
    /// In the forest, nearer to the lowest forest than to the tree line.
    pub forest_low: usize,
    /// In the forest, nearer to the tree line.
    pub forest_high: usize,
    /// In the dwarf-pine belt.
    pub belt: usize,
    /// On grass above the belt.
    pub high_grass: usize,
    /// On rock or scree above the belt.
    pub high_rock: usize,
    /// On rock or scree below the tree line.
    pub low_rock: usize,
    /// On snow above the belt.
    pub high_snow: usize,
    /// On steep open grass below the tree line.
    pub steep_grass: usize,
    /// On ground that gets none (the user put them there).
    pub other: usize,
}

/// The numbers of the rocks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RockReport {
    /// The stones.
    pub stones: GroundCounts,
    /// The big rocks.
    pub big_rocks: GroundCounts,
}

/// The counts of `rocks` on the ground of `input`. A rock is of the kind of its id; one of an edit that found no
/// rock is of the kind of its model.
#[must_use]
pub fn rock_report(input: &RockInput<'_>, rocks: &[PlacedObject]) -> RockReport {
    let mut report = RockReport::default();
    for rock in rocks {
        let counts = if is_big(rock) {
            &mut report.big_rocks
        } else {
            &mut report.stones
        };
        counts.total += 1;
        *match ground_at(input, (rock.x, rock.y)) {
            Some(RockGround::ForestLow) => &mut counts.forest_low,
            Some(RockGround::ForestHigh) => &mut counts.forest_high,
            Some(RockGround::Belt) => &mut counts.belt,
            Some(RockGround::HighGrass) => &mut counts.high_grass,
            Some(RockGround::HighRock) => &mut counts.high_rock,
            Some(RockGround::LowRock) => &mut counts.low_rock,
            Some(RockGround::HighSnow) => &mut counts.high_snow,
            Some(RockGround::SteepGrass) => &mut counts.steep_grass,
            None => &mut counts.other,
        } += 1;
    }
    report
}
