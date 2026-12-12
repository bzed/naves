// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mission script the mod ships: the weather and the temperatures of the map's climate.

use naves_core::climate::Climate;
use naves_core::project::Project;
use naves_export::scripts::{MISSION_SCRIPT_DIR, mission_script, world_data_class};

fn project() -> Project {
    Project::new("Berchtesgaden", 47.585, 12.965, 2000.0)
}

#[test]
fn the_script_gives_this_world_its_climates_world_data() {
    // The game switches on the lowercased world name and gives every name it does not know Chernarus' weather
    // (`MissionBase.InitialiseWorldData`), so the map has to answer for its own name.
    for (climate, data, music) in [
        (
            Climate::Temperate,
            "EnochData",
            "DynamicMusicPlayerRegistryEnoch",
        ),
        (
            Climate::Cold,
            "SakhalData",
            "DynamicMusicPlayerRegistrySakhal",
        ),
        (
            Climate::Dry,
            "NasdaraData",
            "DynamicMusicPlayerRegistryNasdara",
        ),
    ] {
        let mut p = project();
        p.climate = climate;
        let text = mission_script(&p);
        assert!(text.contains("modded class MissionBase"), "{text}");
        assert!(
            text.contains("override void InitialiseWorldData()"),
            "{text}"
        );
        assert!(
            text.contains("worldName.ToLower();")
                && text.contains(r#"worldName == "berchtesgaden""#),
            "the override answers for this world only: {text}"
        );
        assert!(
            text.contains(&format!("class Naves_berchtesgaden_WorldData : {data}")),
            "{}: {text}",
            climate.id()
        );
        assert!(
            text.contains("m_WorldData = new Naves_berchtesgaden_WorldData();"),
            "{}: {text}",
            climate.id()
        );
        assert!(
            text.contains(&format!("m_DynamicMusicPlayerRegistry = new {music}();")),
            "{}: {text}",
            climate.id()
        );
        assert!(
            text.contains("super.InitialiseWorldData();"),
            "every other world keeps what the game does: {text}"
        );
        assert!(!text.contains("ChernarusPlusData"), "{text}");
    }
}

#[test]
fn script_without_weather_unchanged() {
    // The golden copies are today's script, before the weather table was applied: a project without a [weather]
    // section keeps exactly the script it had.
    for (climate, expected) in [
        (Climate::Temperate, include_str!("data/scripts/temperate.c")),
        (Climate::Cold, include_str!("data/scripts/cold.c")),
        (Climate::Dry, include_str!("data/scripts/dry.c")),
    ] {
        let mut p = project();
        p.climate = climate;
        assert!(p.weather.is_none());
        assert_eq!(mission_script(&p), expected, "{}", climate.id());
    }
}

#[test]
fn the_script_is_the_same_every_time() {
    let p = project();
    assert_eq!(mission_script(&p), mission_script(&p));
    assert!(
        MISSION_SCRIPT_DIR.ends_with("5_Mission"),
        "{MISSION_SCRIPT_DIR}"
    );
}

#[test]
fn the_world_data_names_no_player_restricted_areas() {
    // Sakhal's world data names pra/warheadstorage.json, which the game looks for under this world's name
    // (`CfgPlayerRestrictedAreaHandler.LoadData`); the map has no such file, so a cold map logged an error at
    // every mission start.
    let mut p = project();
    p.climate = Climate::Cold;
    let text = mission_script(&p);
    assert_eq!(
        world_data_class("berchtesgaden"),
        "Naves_berchtesgaden_WorldData"
    );
    assert!(
        text.contains("override TStringArray GetDefaultPRAPaths()")
            && text.contains("return null;"),
        "{text}"
    );
}
