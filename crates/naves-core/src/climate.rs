// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The climate of a world (design 5.1).
//!
//! The climate is the weather of a whole map: it picks the world the terrain config inherits and the default ground
//! material of every ground class. It does not decide the ground class of a place: that comes from the data, so snow
//! lies on a mountain of a map with a temperate climate as well.

use serde::{Deserialize, Serialize};

/// The climate of a world: the top-level `climate` of the project file.
#[derive(Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Climate {
    /// The weather of Livonia (`Enoch`); the default.
    #[default]
    Temperate,
    /// Snow and freezing weather.
    Cold,
    /// Desert and dry grassland.
    Dry,
}

impl Climate {
    /// The snow line of the climate in real metres, above which snow covers ground that no source decides: 2900 m
    /// under a temperate climate, 1200 m in the cold one and 4500 m in the dry one.
    #[must_use]
    pub fn snow_line_m(self) -> f64 {
        match self {
            Climate::Temperate => 2900.0,
            Climate::Cold => 1200.0,
            Climate::Dry => 4500.0,
        }
    }

    /// The name of the climate in the project file: `"temperate"`, `"cold"` or `"dry"`.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Climate::Temperate => "temperate",
            Climate::Cold => "cold",
            Climate::Dry => "dry",
        }
    }

    /// The vanilla map whose weather a map of this climate has: `Livonia`, `Sakhal` or `Nasdara`. A map without a
    /// `[weather.real]` table has the temperatures and the sunrise and sunset of that map's `WorldData`.
    #[must_use]
    pub fn map_name(self) -> &'static str {
        match self {
            Climate::Temperate => "Livonia",
            Climate::Cold => "Sakhal",
            Climate::Dry => "Nasdara",
        }
    }

    /// The `CfgWorlds` class the world inherits: Livonia's `Enoch`, and the classes of Sakhal and Nasdara
    /// (`docs/formats/terrain-layers.md`).
    #[must_use]
    pub fn world_class(self) -> &'static str {
        match self {
            Climate::Temperate => "Enoch",
            Climate::Cold => "Sakhal",
            Climate::Dry => "Nasdara",
        }
    }

    /// The addon that defines [`Climate::world_class`], for the world's `requiredAddons`: Enoch's class comes from
    /// `Addons/worlds_enoch.pbo`, and the class of the other two from the pack their own addons require
    /// (`DZ_Worlds_Sakhal`, `DZ_Worlds_Nasdara`).
    #[must_use]
    pub fn world_addon(self) -> &'static str {
        match self {
            Climate::Temperate => "DZ_Worlds_Enoch",
            Climate::Cold => "DZ_Worlds_Sakhal",
            Climate::Dry => "DZ_Worlds_Nasdara",
        }
    }

    /// The archive of the DLC pack that defines [`Climate::world_class`], relative to the DayZ install:
    /// `sakhal/Addons/worlds_sakhal.ebo` for the cold climate, `nasdara/addons/worlds_nasdara.ebo` for the dry one.
    /// `None` for the temperate climate, whose `Enoch` class ships in the game's own `Addons/` for every player.
    ///
    /// A client that lacks the archive does not know the class and cannot load a world that inherits it; a build
    /// says so in a warning.
    #[must_use]
    pub fn world_pack(self) -> Option<&'static str> {
        match self {
            Climate::Temperate => None,
            Climate::Cold => Some("sakhal/Addons/worlds_sakhal.ebo"),
            Climate::Dry => Some("nasdara/addons/worlds_nasdara.ebo"),
        }
    }

    /// The vanilla `WorldData` class of the climate: `EnochData`, `SakhalData` or `NasdaraData`
    /// (`scripts\4_World\Classes\Worlds\`). It carries the temperatures of the coldest and the warmest month, sunrise
    /// and sunset, and the weather setup of the world (snowfall, the sandstorm).
    #[must_use]
    pub fn world_data_class(self) -> &'static str {
        match self {
            Climate::Temperate => "EnochData",
            Climate::Cold => "SakhalData",
            Climate::Dry => "NasdaraData",
        }
    }

    /// The `DynamicMusicPlayerRegistry` of the climate, which the game sets next to the world data: the mission
    /// needs one of these, and it picks the music of the world.
    #[must_use]
    pub fn music_registry_class(self) -> &'static str {
        match self {
            Climate::Temperate => "DynamicMusicPlayerRegistryEnoch",
            Climate::Cold => "DynamicMusicPlayerRegistrySakhal",
            Climate::Dry => "DynamicMusicPlayerRegistryNasdara",
        }
    }

    /// Whether this is the default climate, which a project file leaves out.
    #[must_use]
    pub fn is_temperate(&self) -> bool {
        *self == Climate::Temperate
    }
}
