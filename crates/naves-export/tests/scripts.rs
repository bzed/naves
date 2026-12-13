// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mission script the mod ships: the weather and the temperatures of the map's climate.

use naves_core::climate::Climate;
use naves_core::project::Project;
use naves_core::weather::{RealWeather, WeatherSettings, sun_times};
use naves_export::scripts::{MISSION_SCRIPT_DIR, mission_script, world_data_class};
use naves_export::weather_fetch::SOURCE;

fn project() -> Project {
    Project::new("Berchtesgaden", 47.585, 12.965, 2000.0)
}

/// A real weather table with plausible values for Berchtesgaden, January first, from the source `naves weather
/// fetch` records.
fn real_weather() -> RealWeather {
    RealWeather {
        source: SOURCE.to_string(),
        fetched_year: 2026,
        lat: 47.63,
        lon: 12.97,
        ref_elevation_m: 610.0,
        t_max_c: [
            2.1, 4.0, 8.5, 13.4, 18.2, 21.6, 23.4, 22.8, 19.1, 14.2, 7.6, 3.2,
        ],
        t_min_c: [
            -4.3, -3.7, -0.6, 3.1, 7.6, 11.0, 12.8, 12.4, 9.3, 5.2, 0.6, -3.1,
        ],
        wet_days: [
            0.44, 0.42, 0.47, 0.45, 0.50, 0.53, 0.55, 0.54, 0.44, 0.40, 0.43, 0.46,
        ],
        snow_share: [
            0.62, 0.55, 0.35, 0.12, 0.02, 0.0, 0.0, 0.0, 0.0, 0.04, 0.28, 0.51,
        ],
        cloud_cover: [
            0.72, 0.68, 0.65, 0.62, 0.61, 0.60, 0.58, 0.58, 0.63, 0.66, 0.74, 0.75,
        ],
        rel_humidity: [
            0.82, 0.79, 0.72, 0.68, 0.67, 0.66, 0.65, 0.67, 0.72, 0.76, 0.81, 0.83,
        ],
        wind_dir_deg: [
            250.0, 245.0, 230.0, 210.0, 195.0, 190.0, 200.0, 210.0, 225.0, 240.0, 250.0, 255.0,
        ],
        wind_speed_ms: [4.2, 4.4, 4.8, 4.6, 4.2, 4.0, 3.8, 3.7, 3.9, 4.0, 4.1, 4.3],
    }
}

/// The project of `real_weather`, with the given climate.
fn real_project(climate: Climate) -> Project {
    let mut p = project();
    p.climate = climate;
    p.weather = Some(WeatherSettings {
        real: Some(real_weather()),
        ..WeatherSettings::default()
    });
    p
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
fn script_with_a_table_matches_the_goldens() {
    // One golden per climate: the same fixed table, so the copies differ only in the class the climate brings.
    for (climate, expected) in [
        (
            Climate::Temperate,
            include_str!("data/scripts/real_temperate.c"),
        ),
        (Climate::Cold, include_str!("data/scripts/real_cold.c")),
        (Climate::Dry, include_str!("data/scripts/real_dry.c")),
    ] {
        assert_eq!(
            mission_script(&real_project(climate)),
            expected,
            "{}",
            climate.id()
        );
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

#[test]
fn script_limits_only() {
    // A [weather] section without a fetched table only limits the temperatures: the rest of the class body stays
    // as it is, so a project that sets the limits alone gets no weather engine of its own.
    let mut p = project();
    p.weather = Some(WeatherSettings::default());
    let text = mission_script(&p);
    assert!(text.contains("NAVES_MIN_TEMP = -20.0000"), "{text}");
    assert!(text.contains("NAVES_MAX_TEMP = 38.0000"), "{text}");
    assert!(
        text.contains("super.GetBaseEnvTemperatureAtPosition(pos)"),
        "{text}"
    );
    for absent in [
        "WeatherOnBeforeChange",
        "CalculateWind",
        "NAVES_REF_ELEVATION",
        "m_NavesHumidity",
    ] {
        assert!(!text.contains(absent), "{absent} without a table: {text}");
    }
}

#[test]
fn script_real_weather_every_climate() {
    for (climate, data) in [
        (Climate::Temperate, "EnochData"),
        (Climate::Cold, "SakhalData"),
        (Climate::Dry, "NasdaraData"),
    ] {
        let text = mission_script(&real_project(climate));
        assert!(
            text.contains(&format!("class Naves_berchtesgaden_WorldData : {data}")),
            "{}: {text}",
            climate.id()
        );
        for expected in [
            "override bool WeatherOnBeforeChange",
            "protected override void CalculateWind",
            "super.CalculateWind(",
            "if (m_IsSandstorm)",
            "NavesApplyPrecipitationLimits();",
            "GetEnvironmentMaxTemps().Count() != 12",
            "m_TemperaturePerHeightReductionModifier = 0;",
            "m_Sunrise_Jan = ",
            "m_NavesHumidity = {",
            "m_NavesWindX = {",
            "return null;",
        ] {
            assert!(
                text.contains(expected),
                "{}: {expected}: {text}",
                climate.id()
            );
        }
        // July's mean daily maximum, the warmest value of the table.
        assert!(
            text.contains("m_MaxTemps = {2.1000,4.0000,8.5000,13.4000,18.2000,21.6000,23.4000"),
            "{}: {text}",
            climate.id()
        );
        // The sandstorm of Nasdara starts at 18 m/s, so the dry wind stays below it.
        let wind_max = if climate == Climate::Dry {
            "NAVES_WIND_MAX = 17.0000"
        } else {
            "NAVES_WIND_MAX = 20.0000"
        };
        assert!(text.contains(wind_max), "{}: {text}", climate.id());
    }
}

#[test]
fn script_height_scale() {
    let mut p = real_project(Climate::Temperate);
    p.scale.height = 0.5;
    let text = mission_script(&p);
    assert!(text.contains("NAVES_HEIGHT_SCALE = 0.50000000"), "{text}");
}

#[test]
fn script_height_scale_keeps_small_values() {
    // The script divides the height by the scale, so a small scale must not come out as 0.0000.
    let mut p = real_project(Climate::Temperate);
    p.scale.height = 0.05;
    let text = mission_script(&p);
    assert!(text.contains("NAVES_HEIGHT_SCALE = 0.05000000"), "{text}");
}

#[test]
fn script_height_scale_is_never_zero() {
    // Validation allows any positive scale; the printed factor must still not round to zero.
    let mut p = real_project(Climate::Temperate);
    p.scale.height = 1e-9;
    let text = mission_script(&p);
    assert!(text.contains("NAVES_HEIGHT_SCALE = 0.00000100"), "{text}");
}

#[test]
fn the_first_precipitation_choice_takes_the_temperature_anew() {
    // The constructor computes the base temperature before the server's date is set (the game check of 2026-12-12
    // saw 8.8 °C on a January morning with -10 °C a minute later), and the first overcast change fixes rain or snow
    // until the next one, often for most of an hour: so the temperature is taken anew before that first choice.
    let text = mission_script(&real_project(Climate::Temperate));
    let first = text
        .find("if (!m_NavesPrecipDecided)")
        .expect("the first choice");
    let rest = &text[first..];
    let anew = rest
        .find("UpdateBaseEnvTemperature(0);")
        .expect("the temperature taken anew");
    let choice = rest
        .find("NavesDecidePrecipitation();")
        .expect("the choice");
    assert!(anew < choice, "{rest}");
    assert!(rest[..anew].contains("m_EnTempUpdated = false;"), "{rest}");
}

#[test]
fn script_guards_its_divisions() {
    let text = mission_script(&real_project(Climate::Temperate));
    // The lapse rate is asked for whatever temperature the game holds: an admin's cfggameplay.json temperatures
    // bypass the project's validation, and the Magnus term and the 850 hPa term only hold for air from -80 to 60 °C.
    assert!(text.contains("t = Math.Clamp(t, -80.0, 60.0);"), "{text}");
    // A climate's rain threshold can be 1, which would divide by zero.
    assert!(text.contains("Math.Max(1.0 - thr, 0.01)"), "{text}");
}

#[test]
fn script_sun_times() {
    let text = mission_script(&real_project(Climate::Temperate));
    let sun = sun_times(real_weather().lat);
    for (field, value) in [
        ("m_Sunrise_Jan", sun.sunrise_jan),
        ("m_Sunset_Jan", sun.sunset_jan),
        ("m_Sunrise_Jul", sun.sunrise_jul),
        ("m_Sunset_Jul", sun.sunset_jul),
    ] {
        assert!(
            text.contains(&format!("{field} = {value:.4};")),
            "{field}: {text}"
        );
    }
    assert!(text.contains("m_LongestDayOfYear = 172;"), "{text}");
}

#[test]
fn script_attribution_header() {
    // The map carries the credits of the real weather in the header comment of its script, above the class: the
    // Open-Meteo credit (CC BY 4.0) and the Copernicus notice with the year of the fetch.
    let text = mission_script(&real_project(Climate::Temperate));
    let (header, rest) = text
        .split_once("class Naves_berchtesgaden_WorldData")
        .unwrap_or_else(|| panic!("no class in the script: {text}"));
    assert!(header.starts_with("// Made with Naves"), "{header}");
    for expected in [
        "Weather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0",
        "Generated using Copernicus Climate Change Service information 2026",
    ] {
        assert!(header.contains(expected), "{expected}:\n{header}");
    }
    // the bare source line of the table is no credit of its own
    assert!(!header.contains(SOURCE), "{header}");
    // the credits stay in the comment: the class itself is the same as without them
    assert!(
        rest.contains("const float NAVES_MIN_TEMP = -20.0000;"),
        "{rest}"
    );

    // A [weather] section without a table uses no Open-Meteo data, so it carries no such credit.
    let mut p = project();
    p.weather = Some(WeatherSettings::default());
    let text = mission_script(&p);
    for absent in [
        "Open-Meteo",
        "Copernicus Climate Change Service",
        "CC BY 4.0",
    ] {
        assert!(!text.contains(absent), "{absent} without a table: {text}");
    }
}

#[test]
fn script_credits_follow_the_source() {
    // The two notices belong to the data of the fetch: the CC BY 4.0 licence of Open-Meteo and the Copernicus
    // service. A table from anywhere else carries the source it names, in one comment line.
    let mut p = real_project(Climate::Temperate);
    if let Some(settings) = &mut p.weather
        && let Some(real) = &mut settings.real
    {
        real.source = "Weather station of the valley, 2019-2024".to_string();
    }
    let text = mission_script(&p);
    let (header, rest) = text
        .split_once("class Naves_berchtesgaden_WorldData")
        .unwrap_or_else(|| panic!("no class in the script: {text}"));
    assert!(
        header.contains("// Weather data: Weather station of the valley, 2019-2024\n"),
        "{header}"
    );
    for absent in [
        "Open-Meteo",
        "Copernicus Climate Change Service",
        "CC BY 4.0",
    ] {
        assert!(!text.contains(absent), "{absent}: {text}");
    }
    // the credit is the only place the source appears
    assert_eq!(
        text.matches("Weather station of the valley, 2019-2024")
            .count(),
        1,
        "{text}"
    );
    assert!(!rest.contains("Weather station of the valley"), "{rest}");
}

#[test]
fn script_deterministic() {
    let p = real_project(Climate::Cold);
    assert_eq!(mission_script(&p), mission_script(&p));
}

#[test]
fn script_no_vanilla_copy() {
    // Clean-room: the script subclasses the vanilla machine and adds its own logic; none of vanilla's own
    // weather code comes along.
    let text = mission_script(&real_project(Climate::Dry));
    for absent in [
        "WEATHER_DATA_LOGGING",
        "LIVONIA_ARTY_STRIKE_POS",
        "m_SameWeatherCnt",
        "ChernarusPlusData",
    ] {
        assert!(!text.contains(absent), "{absent}: {text}");
    }
}
