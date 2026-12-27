// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a level is doing while it is generated: the stage the generation is at, and whether it failed.

use super::NavesApp;
use super::levels::Level;
use super::worker::{HeightmapState, RoadsState};

/// The stages of the generation of the roads, in the order they run. The generation reports more lines than
/// these; each belongs to one stage ([`road_stage`]).
pub const ROAD_STAGES: [&str; 6] = [
    "Reading the data",
    "Reading the road pieces",
    "Placing the roads",
    "Shaping the terrain",
    "Planting the vegetation",
    "Checking the roads",
];

/// The stage, counted from 1, that a progress line of the generation belongs to; `None` for a line no stage
/// knows. The lines are those `naves_export::generate::generate_from` reports.
#[must_use]
pub fn road_stage(line: &str) -> Option<usize> {
    const STARTS: [(&str, usize); 16] = [
        ("Reading the road pieces", 2),
        ("Reading the", 1),
        ("Sampling the heightmap", 1),
        ("Merging the imagery", 1),
        ("Placing the roads", 3),
        ("Planning the tight curves", 3),
        ("Smoothing the road lines", 3),
        ("Assessing the lots", 3),
        ("Shaping the terrain", 4),
        ("Deciding the ground", 4),
        ("Deciding where the forest grows", 5),
        ("Placing the forest objects", 5),
        ("Placing the big rocks", 5),
        ("Planting the vegetation", 5),
        ("Placing the stones", 5),
        ("Checking the roads", 6),
    ];
    STARTS
        .iter()
        .find(|(start, _)| line.starts_with(start))
        .map(|(_, stage)| *stage)
}

/// Where the generation of the roads is: the last stage it reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoadProgress {
    stage: usize,
}

impl Default for RoadProgress {
    fn default() -> Self {
        Self { stage: 1 }
    }
}

impl RoadProgress {
    /// Takes in a progress line; a line no stage knows keeps the stage.
    pub fn note(&mut self, line: &str) {
        if let Some(stage) = road_stage(line) {
            self.stage = stage;
        }
    }

    /// "Placing the roads, 3 of 6 stages".
    #[must_use]
    pub fn text(self) -> String {
        let name = ROAD_STAGES
            .get(self.stage.saturating_sub(1))
            .copied()
            .unwrap_or_default();
        format!("{name}, {} of {} stages", self.stage, ROAD_STAGES.len())
    }
}

/// What a level is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LevelWork {
    /// Nothing, or it is done.
    Idle,
    /// It is being generated; the text says what happens.
    Working(String),
    /// It could not be generated; the text says why.
    Failed(String),
}

impl LevelWork {
    /// What a screen reader hears after the level's name: empty while idle.
    #[must_use]
    pub fn spoken(&self) -> String {
        match self {
            LevelWork::Idle => String::new(),
            LevelWork::Working(text) => format!("Generating: {}", lower_first(text)),
            LevelWork::Failed(reason) => format!("▲ Failed: {reason}"),
        }
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

impl NavesApp {
    /// What `level` is doing: the terrain and the ground come from the heightmap, the roads and the objects from
    /// the generation of the roads.
    #[must_use]
    pub(super) fn level_work(&self, level: Level) -> LevelWork {
        match level {
            Level::Terrain | Level::Ground => match &self.heightmap {
                HeightmapState::Loading => {
                    LevelWork::Working("Reading the elevation data".to_owned())
                }
                HeightmapState::Failed(error) => LevelWork::Failed(error.clone()),
                HeightmapState::NoDem | HeightmapState::Ready(_) => LevelWork::Idle,
            },
            // roads that are there while new ones are made (after an edit of the terrain) stay on the map, and the level
            // still says what goes on
            Level::Roads | Level::Objects => match &self.roads {
                RoadsState::Generating | RoadsState::Ready(_) if self.roads_stopping.is_some() => {
                    LevelWork::Working("Stopping the last generation".to_owned())
                }
                RoadsState::Ready(_) if self.roads_job.is_some() => {
                    LevelWork::Working(self.roads_progress.text())
                }
                RoadsState::Generating => LevelWork::Working(self.roads_progress.text()),
                RoadsState::Failed(error) | RoadsState::ToolsMissing(error) => {
                    LevelWork::Failed(error.clone())
                }
                RoadsState::NoDem | RoadsState::NoOsm | RoadsState::Ready(_) => LevelWork::Idle,
            },
            _ => LevelWork::Idle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_the_generation_belongs_to_a_stage() {
        for (line, stage) in [
            ("Reading the elevation data", 1),
            ("Sampling the heightmap", 1),
            ("Reading the OpenStreetMap data", 1),
            ("Reading the land cover", 1),
            ("Reading the roads", 1),
            ("Reading the road pieces of the game", 2),
            ("Placing the roads", 3),
            ("Planning the tight curves (0.3 s)", 3),
            ("Smoothing the road lines (1.0 s)", 3),
            ("Assessing the lots (0.1 s)", 3),
            ("Placing the roads again with bridges over the dips", 3),
            ("Shaping the terrain to the roads", 4),
            ("Deciding the ground", 4),
            ("Deciding where the forest grows", 5),
            ("Placing the forest objects", 5),
            ("Placing the big rocks", 5),
            ("Planting the vegetation", 5),
            ("Placing the stones", 5),
            ("Checking the roads", 6),
        ] {
            assert_eq!(road_stage(line), Some(stage), "{line}");
        }
        assert_eq!(road_stage("something new"), None);
    }

    #[test]
    fn the_text_names_the_stage_and_counts() {
        let mut stage = RoadProgress::default();
        assert_eq!(stage.text(), "Reading the data, 1 of 6 stages");
        stage.note("Smoothing the road lines (1.0 s)");
        assert_eq!(stage.text(), "Placing the roads, 3 of 6 stages");
        // a line no stage knows keeps the stage it is in
        stage.note("something new");
        assert_eq!(stage.text(), "Placing the roads, 3 of 6 stages");
    }
}
