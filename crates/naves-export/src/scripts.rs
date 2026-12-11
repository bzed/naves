// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mission script the mod ships: the weather and the temperatures of the world's climate.
//!
//! A world class (`Enoch`, `Sakhal`, `Nasdara`) brings sky, weather stages and ocean by reference, but not the
//! climate's values. `MissionBase.InitialiseWorldData()` picks the mission's `WorldData` and its music registry by
//! the lowercased world name, and every name it does not know gets Chernarus' (`ChernarusPlusData`, vanilla
//! `scripts\5_Mission\mission\missionBase.c`). A map of our own is such a name, so without a script it would be as
//! mild as Chernarus whatever its world class says. The script below overrides that method for this world and keeps
//! what the game does for every other one.

use naves_core::project::Project;

/// The folder of the mod's mission scripts, inside the world's PBO (`5_Mission`, so that the override compiles after
/// the game's own mission module and can see the `WorldData` classes).
pub const MISSION_SCRIPT_DIR: &str = "scripts/5_Mission";

/// The name of the script file in [`MISSION_SCRIPT_DIR`].
pub const MISSION_SCRIPT_FILE: &str = "naves_climate.c";

/// The `WorldData` class the mission script declares for `world`: the climate's class without the player restricted
/// areas of its vanilla map. The name holds the world name, so two Náves maps loaded together do not clash.
#[must_use]
pub fn world_data_class(world: &str) -> String {
    format!("Naves_{world}_WorldData")
}

/// The mission script of `project`: a `MissionBase` that sets the `WorldData` and the music registry of the
/// project's climate when the game asks for this world's, and calls the game's own method for every other world.
///
/// The `WorldData` classes carry the temperatures of the coldest and the warmest month, sunrise and sunset and the
/// weather setup (snowfall on Sakhal, the sandstorm on Nasdara), so this is what makes the climate of a map felt.
#[must_use]
pub fn mission_script(project: &Project) -> String {
    let world = &project.world;
    let climate = project.climate;
    format!(
        r#"// Made with Naves: the weather and the temperatures of this map's climate ({climate}).
//
// The game picks the mission's WorldData by the lowercased world name, and gives every name it does not know
// Chernarus' weather (vanilla scripts\5_Mission\mission\missionBase.c, InitialiseWorldData). This map is such a
// name: the method below sets the world data of its climate instead, which carries the temperatures, sunrise,
// sunset, snowfall and sandstorm of that climate.
//
// The world data of a climate is taken with one change: it names no player restricted areas. Sakhal's names
// pra/warheadstorage.json, and the game looks for that file under this world's name, which this map does not have
// (an error at every mission start). With enableCfgGameplayFile = 1 the areas of cfggameplay.json apply as before.
class {class} : {data}
{{
	override TStringArray GetDefaultPRAPaths()
	{{
		return null;
	}}
}};

modded class MissionBase
{{
	override void InitialiseWorldData()
	{{
		string worldName = "empty";
		g_Game.GetWorldName(worldName);
		worldName.ToLower();
		if (worldName == "{world}")
		{{
			m_WorldData = new {class}();
			m_DynamicMusicPlayerRegistry = new {music}();
			return;
		}}
		super.InitialiseWorldData();
	}}
}};
"#,
        climate = climate.id(),
        data = climate.world_data_class(),
        class = world_data_class(world),
        music = climate.music_registry_class(),
    )
}
