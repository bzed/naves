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
//!
//! A project without a `[weather]` section gets exactly that script, and nothing else: the weather of its climate.
//!
//! With `[weather]` the class carries the map's own weather as well:
//! - the temperature limits, which every reading of the base temperature is kept inside;
//! - with `[weather.real]`, the table of the place's real monthly weather: the mean minimum and maximum
//!   temperatures, sunrise and sunset, the mean humidity, the snow share, the weather chances and the wind. The
//!   class re-applies its rain and snowfall limits after every `super` call, because each vanilla machine
//!   re-applies its own limits at the top of `WeatherOnBeforeChange`.
//!
//! The temperature is changed in `WorldData.GetBaseEnvTemperatureAtPosition`, not in `Environment`: players, items,
//! fireplaces and thermometers all read the temperature there (through `GetBaseEnvTemperatureAtObject` and
//! `GetTemperature`), so one method keeps them in agreement. `DeerIsle` offsets the temperature per player in
//! `Environment` instead, which leaves the items, the fires and the thermometers at the unchanged value.

use naves_core::climate::Climate;
use naves_core::project::Project;
use naves_core::weather::{
    RealWeather, WeatherSettings, humidity_baseline, soft_max_temp, sun_times, weather_chances,
    wind_to_vector,
};

use crate::weather_fetch::SOURCE as WEATHER_SOURCE;

/// The folder of the mod's mission scripts, inside the world's PBO (`5_Mission`, so that the override compiles after
/// the game's own mission module and can see the `WorldData` classes).
pub const MISSION_SCRIPT_DIR: &str = "scripts/5_Mission";

/// The name of the script file in [`MISSION_SCRIPT_DIR`].
pub const MISSION_SCRIPT_FILE: &str = "naves_climate.c";

/// The highest wind the map allows on a dry climate, in metres per second: below the 18 m/s at which Nasdara
/// starts its sandstorm, so the table of a dry map never starts one on its own.
const DRY_WIND_MAX_MS: f64 = 17.0;

/// The highest wind the map allows on every other climate, in metres per second: what the vanilla machines set in
/// `WeatherOnBeforeChange`.
const WIND_MAX_MS: f64 = 20.0;

/// The class body of a project without weather: no temperatures of its own.
const NO_WEATHER_BODY: &str =
    "\toverride TStringArray GetDefaultPRAPaths()\n\t{\n\t\treturn null;\n\t}\n";

/// The base temperature of a map with `[weather]`: what the climate gives, kept inside the map's limits.
const BASE_TEMP_BLOCK: &str = "\toverride float GetBaseEnvTemperature()\n\t{\n\t\treturn Math.Clamp(super.GetBaseEnvTemperature(), NAVES_MIN_TEMP, NAVES_MAX_TEMP);\n\t}\n";

/// The base temperature at a place of a map with `[weather]` and no table: kept inside the map's limits.
const LIMITED_POSITION_BLOCK: &str = "\n\toverride float GetBaseEnvTemperatureAtPosition(vector pos)\n\t{\n\t\treturn Math.Clamp(super.GetBaseEnvTemperatureAtPosition(pos), NAVES_MIN_TEMP, NAVES_MAX_TEMP);\n\t}\n";

/// The base temperature at a place of a map with a table: it cools with the height above the reference point at
/// the lapse rate of the month's air, moist air cooling more slowly than dry air (see [`naves_core::weather`]).
const LAPSE_POSITION_BLOCK: &str = r"
	override float GetBaseEnvTemperatureAtPosition(vector pos)
	{
		float t0 = m_EnvironmentTemperature;
		float hum = Math.Max(m_NavesHumidity[m_NavesMonth - 1], m_Weather.GetOvercast().GetActual());
		float lapse = 0.98 + (NavesMoistLapse(t0) - 0.98) * hum;
		float h = pos[1] / NAVES_HEIGHT_SCALE;
		return Math.Clamp(t0 - lapse * (h - NAVES_REF_ELEVATION) / 100.0, NAVES_MIN_TEMP, NAVES_MAX_TEMP);
	}
";

/// The weather engine of a map with a table: the precipitation of the month, the chances of a change and the wind.
///
/// Every vanilla machine re-applies its rain and snowfall limits at the top of `WeatherOnBeforeChange`, so ours are
/// re-applied after each `super` call. `RAIN` and `SNOWFALL` are answered without `super`: the table decides whether
/// it rains or snows, not the climate's fixed limits.
const WEATHER_MACHINE_BLOCK: &str = r"
	override bool WeatherOnBeforeChange(EWeatherPhenomenon type, float actual, float change, float time)
	{
		int m = m_NavesMonth - 1;
		if (!m_NavesPrecipDecided)
		{
			// the constructor's temperature can be of the engine's start date, not the server's
			m_EnTempUpdated = false;
			UpdateBaseEnvTemperature(0);
			m = m_NavesMonth - 1;
			NavesDecidePrecipitation();
		}
		if (type == EWeatherPhenomenon.RAIN || type == EWeatherPhenomenon.SNOWFALL)
		{
			NavesApplyPrecipitationLimits();
			NavesPrecipitation();
			return true;
		}
		if (type == EWeatherPhenomenon.OVERCAST)
		{
			m_WeatherDefaultSettings.m_ClearWeatherChance = m_NavesClear[m];
			m_WeatherDefaultSettings.m_BadWeatherChance = m_NavesBad[m];
			m_ClearWeatherChance = m_NavesClear[m];
			m_BadWeatherChance = m_NavesBad[m];
			NavesDecidePrecipitation();
		}
		bool result = super.WeatherOnBeforeChange(type, actual, change, time);
		// every vanilla machine re-applies its own limits on each call
		NavesApplyPrecipitationLimits();
		if (type == EWeatherPhenomenon.OVERCAST)
			NavesPrecipitation();
		return result;
	}

	protected void NavesDecidePrecipitation()
	{
		float t = m_EnvironmentTemperature;
		if (t < 0)
			m_NavesSnow = true;
		else if (t > 2)
			m_NavesSnow = false;
		else
			m_NavesSnow = Math.RandomFloat01() < m_NavesSnowShare[m_NavesMonth - 1];
		m_NavesPrecipDecided = true;
	}

	protected void NavesApplyPrecipitationLimits()
	{
		float thr = m_WeatherDefaultSettings.m_RainThreshold;
		if (m_NavesSnow)
		{
			m_Weather.GetRain().SetLimits(0, 0);
			m_Weather.GetSnowfall().SetLimits(0, 1);
			m_Weather.SetSnowfallThresholds(thr, 1.0, 60);
		}
		else
		{
			m_Weather.GetSnowfall().SetLimits(0, 0);
			m_Weather.GetRain().SetLimits(0, 1);
			m_Weather.SetRainThresholds(thr, 1.0, 60);
		}
	}

	protected void NavesPrecipitation()
	{
		WorldDataWeatherSettings s = m_WeatherDefaultSettings;
		WeatherPhenomenon active = m_Weather.GetRain();
		WeatherPhenomenon inactive = m_Weather.GetSnowfall();
		if (m_NavesSnow)
		{
			active = m_Weather.GetSnowfall();
			inactive = m_Weather.GetRain();
		}
		inactive.Set(0, Math.RandomIntInclusive(s.m_RainTimeMin, s.m_RainTimeMax), s.m_RainLengthMin);
		float o = m_Weather.GetOvercast().GetActual();
		float thr = s.m_RainThreshold;
		if (o < thr)
		{
			active.Set(0, Math.RandomIntInclusive(s.m_RainTimeMin, s.m_RainTimeMax), s.m_RainLengthMin);
			return;
		}
		float value = Math.Clamp((o - thr) / Math.Max(1.0 - thr, 0.01), 0.1, 1.0) * Math.RandomFloatInclusive(0.6, 1.0);
		active.Set(value, Math.RandomIntInclusive(s.m_RainTimeMin, s.m_RainTimeMax), Math.RandomIntInclusive(s.m_RainLengthMin, s.m_RainLengthMax));
	}

	protected override void CalculateWind(int newWeather, bool suddenChange, out float magnitude, out float direction)
	{
		// the climate's own wind first: on Nasdara it is what starts the sandstorm
		super.CalculateWind(newWeather, suddenChange, magnitude, direction);
		if (m_IsSandstorm)
			return;
		int m = m_NavesMonth - 1;
		float k = Math.RandomFloatInclusive(0.6, 1.0);
		if (newWeather == WorldDataWeatherConstants.CLEAR_WEATHER)
			k = Math.RandomFloatInclusive(0.4, 0.8);
		else if (newWeather == WorldDataWeatherConstants.BAD_WEATHER)
			k = Math.RandomFloatInclusive(0.9, 1.3);
		magnitude = Math.Clamp(m_NavesWindMs[m] * k, 0.5, NAVES_WIND_MAX);
		direction = Weather.WindDirectionToAngle(Vector(m_NavesWindX[m], 0, m_NavesWindZ[m]));
		direction = Math.WrapFloat(direction + Math.RandomFloatInclusive(-0.4, 0.4), -Math.PI, Math.PI);
	}
";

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
/// A `[weather]` section adds the map's own temperature limits and, once its table is fetched, the real monthly
/// weather of its place.
#[must_use]
pub fn mission_script(project: &Project) -> String {
    use std::fmt::Write as _;
    let class = world_data_class(&project.world);
    let mut text = header(project);
    // writing to a String cannot fail
    let _ = write!(
        text,
        r#"class {class} : {data}
{{
{body}}};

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
        data = project.climate.world_data_class(),
        body = class_body(project),
        world = project.world,
        music = project.climate.music_registry_class(),
    );
    text
}

/// The comment above the class: what the map does about the world data of its climate and, with a real weather
/// table, where its data comes from: the two notices of the fetch, or the source the project names.
fn header(project: &Project) -> String {
    use std::fmt::Write as _;
    let mut text = format!(
        r"// Made with Naves: the weather and the temperatures of this map's climate ({climate}).
//
// The game picks the mission's WorldData by the lowercased world name, and gives every name it does not know
// Chernarus' weather (vanilla scripts\5_Mission\mission\missionBase.c, InitialiseWorldData). This map is such a
// name: the method below sets the world data of its climate instead, which carries the temperatures, sunrise,
// sunset, snowfall and sandstorm of that climate.
//
// The world data of a climate is taken with one change: it names no player restricted areas. Sakhal's names
// pra/warheadstorage.json, and the game looks for that file under this world's name, which this map does not have
// (an error at every mission start). With enableCfgGameplayFile = 1 the areas of cfggameplay.json apply as before.
",
        climate = project.climate.id(),
    );
    if let Some(real) = project
        .weather
        .as_ref()
        .and_then(|weather| weather.real.as_ref())
    {
        // writing to a String cannot fail
        if real.source == WEATHER_SOURCE {
            // the table of the fetch: the credits its licence asks for, one comment line each
            let _ = write!(
                text,
                "//\n// Weather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0\n\
                 // Generated using Copernicus Climate Change Service information {}\n",
                real.fetched_year,
            );
        } else {
            // a table from anywhere else: one line, naming the source as the project does. The validation keeps
            // it one line without control characters, so it stays inside this comment.
            let _ = write!(text, "//\n// Weather data: {}\n", real.source);
        }
    }
    text
}

/// The body of the world data class: only the player restricted areas without a `[weather]` section, the
/// temperature limits with one, and the weather engine with a fetched table. A dry map has the default limits also
/// without the section: Nasdara's summer days are far hotter than a player bears.
fn class_body(project: &Project) -> String {
    let default_limits = WeatherSettings::default();
    let weather = match &project.weather {
        Some(weather) => weather,
        None if project.climate == Climate::Dry => &default_limits,
        None => return NO_WEATHER_BODY.to_string(),
    };
    let mut body = limits_block(project, weather);
    body.push_str(NO_WEATHER_BODY);
    body.push('\n');
    if let Some(real) = &weather.real {
        body.push_str(&real_init_block(real, weather));
        body.push_str(BASE_TEMP_BLOCK);
        body.push_str(LAPSE_POSITION_BLOCK);
        body.push_str(WEATHER_MACHINE_BLOCK);
    } else {
        body.push_str(BASE_TEMP_BLOCK);
        body.push_str(LIMITED_POSITION_BLOCK);
    }
    body
}

/// The temperature limits of the map and, with a fetched table, the fields the table fills.
fn limits_block(project: &Project, weather: &WeatherSettings) -> String {
    use std::fmt::Write as _;
    let min_temp_c = weather.min_temp_c;
    let max_temp_c = weather.max_temp_c;
    let mut block = format!(
        "\tconst float NAVES_MIN_TEMP = {min_temp_c:.4};\n\tconst float NAVES_MAX_TEMP = {max_temp_c:.4};\n"
    );
    let Some(real) = &weather.real else {
        return block;
    };
    let ref_elevation_m = real.ref_elevation_m;
    // validation allows any positive scale; keep the printed factor from rounding to zero
    let scale_height = project.scale.height.max(1e-6);
    let wind_max = if project.climate == Climate::Dry {
        DRY_WIND_MAX_MS
    } else {
        WIND_MAX_MS
    };
    // writing to a String cannot fail
    let _ = write!(
        block,
        r"	const float NAVES_REF_ELEVATION = {ref_elevation_m:.4};
	const float NAVES_HEIGHT_SCALE = {scale_height:.8};
	const float NAVES_WIND_MAX = {wind_max:.4};
	protected float m_NavesHumidity[12];
	protected float m_NavesSnowShare[12];
	protected float m_NavesWindX[12];
	protected float m_NavesWindZ[12];
	protected float m_NavesWindMs[12];
	protected int m_NavesClear[12];
	protected int m_NavesBad[12];
	protected int m_NavesMonth = 1;
	protected bool m_NavesSnow;
	protected bool m_NavesPrecipDecided;

"
    );
    block
}

/// The `Init` of a map with a table, the month it keeps and the moist lapse rate its temperature needs.
///
/// The day and the night of a month come down towards the highest temperature of `limits` with [`soft_max_temp`], which keeps a hot month
/// warmer than the mild ones and never reaches the limit; the script's own clamp is the last guard.
fn real_init_block(real: &RealWeather, limits: &WeatherSettings) -> String {
    let sun = sun_times(real.lat);
    let sunrise_jan = sun.sunrise_jan;
    let sunset_jan = sun.sunset_jan;
    let sunrise_jul = sun.sunrise_jul;
    let sunset_jul = sun.sunset_jul;
    // the same function for both, so a night stays below its day
    let t_min = month_list(
        real.t_min_c
            .iter()
            .copied()
            .map(|t| soft_max_temp(t, limits.min_temp_c, limits.max_temp_c)),
    );
    let t_max = month_list(
        real.t_max_c
            .iter()
            .copied()
            .map(|t| soft_max_temp(t, limits.min_temp_c, limits.max_temp_c)),
    );
    let humidity = month_list(real.rel_humidity.iter().copied().map(humidity_baseline));
    let snow_share = month_list(real.snow_share.iter().copied());
    let wind_x = month_list(
        real.wind_dir_deg
            .iter()
            .copied()
            .map(|from| wind_to_vector(from).0),
    );
    let wind_z = month_list(
        real.wind_dir_deg
            .iter()
            .copied()
            .map(|from| wind_to_vector(from).1),
    );
    let wind_ms = month_list(real.wind_speed_ms.iter().copied());
    let chances: Vec<_> = real
        .wet_days
        .iter()
        .zip(&real.cloud_cover)
        .map(|(wet, cloud)| weather_chances(*wet, *cloud))
        .collect();
    let clear = month_list_int(chances.iter().map(|chances| chances.clear));
    let bad = month_list_int(chances.iter().map(|chances| chances.bad));
    format!(
        r"	override void Init()
	{{
		super.Init();
		m_Sunrise_Jan = {sunrise_jan:.4};
		m_Sunset_Jan = {sunset_jan:.4};
		m_Sunrise_Jul = {sunrise_jul:.4};
		m_Sunset_Jul = {sunset_jul:.4};
		m_LongestDayOfYear = 172;
		// an admin's cfggameplay.json arrays win, as in vanilla
		if (!CfgGameplayHandler.GetEnvironmentMinTemps() || CfgGameplayHandler.GetEnvironmentMinTemps().Count() != 12)
		{{
			m_MinTemps = {{{t_min}}};
		}}
		if (!CfgGameplayHandler.GetEnvironmentMaxTemps() || CfgGameplayHandler.GetEnvironmentMaxTemps().Count() != 12)
		{{
			m_MaxTemps = {{{t_max}}};
		}}
		m_TemperaturePerHeightReductionModifier = 0;
		m_NavesHumidity = {{{humidity}}};
		m_NavesSnowShare = {{{snow_share}}};
		m_NavesWindX = {{{wind_x}}};
		m_NavesWindZ = {{{wind_z}}};
		m_NavesWindMs = {{{wind_ms}}};
		m_NavesClear = {{{clear}}};
		m_NavesBad = {{{bad}}};
		NavesUpdateMonth();
	}}

	protected void NavesUpdateMonth()
	{{
		int year, month, day, hour, minute;
		g_Game.GetWorld().GetDate(year, month, day, hour, minute);
		m_NavesMonth = Math.Clamp(month, 1, 12);
	}}

	override void UpdateBaseEnvTemperature(float timeslice)
	{{
		super.UpdateBaseEnvTemperature(timeslice);
		NavesUpdateMonth();
	}}

	protected float NavesMoistLapse(float t)
	{{
		// an admin's cfggameplay.json temperatures bypass the project's validation
		t = Math.Clamp(t, -80.0, 60.0);
		float es = 6.112 * Math.Pow(Math.EULER, 17.62 * t / (243.12 + t));
		float rs = 0.622 * es / (850.0 - es);
		float tk = t + 273.15;
		return 0.98 * (1.0 + 2501000.0 * rs / (287.0 * tk)) / (1.0 + 2501000.0 * 2501000.0 * rs * 0.622 / (1004.0 * 287.0 * tk * tk));
	}}

"
    )
}

/// Twelve values as the script's array initialiser: comma separated, four decimals, January first.
fn month_list(months: impl Iterator<Item = f64>) -> String {
    months
        .map(|value| format!("{value:.4}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// See [`month_list`]: whole numbers, as the weather chances are.
fn month_list_int(months: impl Iterator<Item = u8>) -> String {
    months
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(",")
}
