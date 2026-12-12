<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Real weather for a Náves world — design

Status: draft, 2026-12-12. Branch `weather`.

## Intent

A map that Náves builds has the weather of the real place it comes from. Today the `climate` setting
(`temperate`, `cold`, `dry`) gives every map the numbers of Livonia, Sakhal or Nasdara. A map of
Berchtesgaden should instead have Berchtesgaden's year: its monthly temperatures, how often it rains or
snows, where the wind comes from. Temperature should also fall with height the way air does, faster in
dry air and slower in moist air, because a mountain map spans 2000 m of real height.

This first stage uses only what the DayZ weather machine already offers, fed with real values. A weather
engine of our own (Foehn, inversions, valley fog seas, alpine afternoon storms, day-to-day variation and
extremes) is a later plan (see *Later*).

## What the game offers (findings, DayZ 1.30 scripts)

All of this is in vanilla `WorldData` (`3_Game/WorldData.c`) and the world classes (`4_World/Classes/Worlds/`).
The map already ships its own subclass, `Naves_<world>_WorldData : <climate's WorldData>`, from
`crates/naves-export/src/scripts.rs`, so every point below can be overridden in the map's own script.

- **Temperature curve:** `m_MinTemps[12]`, `m_MaxTemps[12]` (°C), interpolated between months; the curve
  over a day follows from sunrise and sunset (`m_Sunrise_Jan`, `m_Sunset_Jan`, `m_Sunrise_Jul`,
  `m_Sunset_Jul`, `m_LongestDayOfYear`). Every day of a month has the same curve: averages never produce
  an extreme day.
- **Height:** `GetBaseEnvTemperatureAtPosition(vector pos)` subtracts `pos[1] × m_TemperaturePerHeightReductionModifier`
  (Livonia 0.01 per metre, Chernarus 0.012, Nasdara 0.005). It is public and overridable, and the player
  (`Environment.c`), items (`ItemBase`, `EntityAI`), fireplaces and outdoor thermometers all reach it
  through `GetBaseEnvTemperatureAtObject`. So temperature can depend on position and on the current weather.
- **Other temperature terms**, added on top in `GetTemperature`: overcast × `m_CloudsTemperatureEffectModifier`,
  wind chill (`m_WorldWindCoef`), fog. Sun exposure (`m_TemperatureUnderSunModifier`) and inside-building
  modifiers. Water temperatures per liquid type (`SetupLiquidTemperatures`).
- **Weather machine:** `WeatherOnBeforeChange(type, …)`, called on the server whenever a phenomenon needs
  a new forecast. The world classes pick clear / cloudy / bad weather from `m_ClearWeatherChance` and
  `m_BadWeatherChance`, set rain and storm thresholds, fog by the hour, and wind from the protected
  `CalculateWind(newWeather, suddenChange, out magnitude, out direction)`, which has fixed direction
  ranges per world. Rain and snowfall are separate phenomena with their own overcast thresholds
  (`SetRainThresholds`, `SetSnowfallThresholds`, `GetSnowfall().SetLimits`). Volumetric fog has a top
  height in metres (`SetDynVolFogHeightBias`).
- **Limit:** overcast, rain, snowfall, fog and wind are **one value for the whole map**, synchronised from
  the server. There are no weather regions.
- **Player comfort:** heat comfort is scaled between `ENVIRO_LOW_TEMP_LIMIT = -20 °C` and
  `ENVIRO_HIGH_TEMP_LIMIT = 70 °C`. Sakhal ships winter nights at −10 °C with 2 °C/100 m; Nasdara ships
  July days at 38.4 °C plus up to 8 °C in the sun. Bohemia bends real values for play (Livonia's July
  nights raised from 13 to 20 °C).

## Goals

1. A per-project table of real monthly weather values, stored in `naves.toml`, the single source of truth
   for the build. Builds stay offline and reproducible; the user can edit any value by hand.
2. `naves weather fetch` fills the table from Open-Meteo (ERA5 / ERA5-Land reanalysis, 1991–2020) at the
   area centre.
3. The map script uses the table:
   - monthly minimum and maximum temperatures,
   - sunrise and sunset from the latitude,
   - temperature falling with real height at a rate that depends on humidity,
   - monthly chances of clear and bad weather,
   - rain or snow by temperature,
   - monthly wind direction and strength.
4. A lower and an upper temperature limit, default −20 °C and 38 °C, settable in the project. They apply
   only when the project has a `[weather]` section.
5. Without a `[weather]` section a map builds exactly as today (climate class values, no clamp, no
   overrides).
6. The table drives the weather under every climate (maintainer, 2026-12-12): temperatures, height, sun
   times, weather chances, rain or snow and wind come from the table whether the climate is `temperate`,
   `cold` or `dry`. The climate keeps the look and its special effects: the world class (sky, weather
   stages), Nasdara's sandstorm, ground defaults and music.

## Non-goals

- Weather that differs across the map (impossible in the game; see the limit above).
- Foehn, inversions, valley fog seas, storms by time of day, extremes and day-to-day variation: the later
  weather engine.
- Changing `climate`: it still chooses the world class (sky, weather stages, DLC base), the ground
  defaults and the music. Real data only replaces numbers.
- Server time settings (date, time acceleration): the admin's.
- A GUI editor for the table (later; the GUI may show it read-only if cheap).

## Anti-goals

- Defaults in admin files: the values ship in the map's script, never in `cfggameplay.json`
  (maintainer rule 2026-12-11). An admin's `cfggameplay.json` temperatures still override, as vanilla does.
- Copying Bohemia script bodies (clean-room): we subclass, override, and call `super`; our own logic is
  written from the documented behaviour, not pasted from `Enoch.c`.
- A map that is unplayable because real values are harsh: the limits exist for that.
- Network access at build time, or a secret in the project file, logs or the built mod.

## Approaches considered

- **A. Table in the project, filled from Open-Meteo (chosen by the maintainer).** Daily ERA5 / ERA5-Land
  data, reduced to 12 months. It covers every value the game can use and returns the reference height of
  the temperatures. No key, CC BY 4.0. The free API is for non-commercial use only: the manual says so,
  and a paid key can be given.
- B. Same table from NASA POWER: no use restriction found, but MERRA-2 at ~50 km, no snowfall, no rainy-day
  count and no reference height. Possible as a second source later.
- C. Table only, typed in by hand: no licensing questions, but every map needs research. A covers it,
  because the table stays editable.

## Design

### The table (`naves.toml`)

A new optional top-level section `[weather]`. With it absent, nothing changes. Field names below are a
proposal; the builder may rename them for consistency with the rest of the file.

```toml
[weather]
min_temp_c = -20.0          # limits of the temperature the map's script returns (defaults shown)
max_temp_c = 38.0

[weather.real]              # written by `naves weather fetch`, editable by hand
source = "Open-Meteo ERA5-Land / ERA5, 1991-2020"
lat = 47.63                 # point the data is for (the grid cell Open-Meteo used)
lon = 13.00
ref_elevation_m = 571.0     # real height the temperatures belong to
t_max_c   = [ ... 12 values ... ]   # mean daily maximum per month
t_min_c   = [ ... ]                 # mean daily minimum
wet_days  = [ ... ]                 # share of days with >= 1 mm precipitation, 0..1
snow_share = [ ... ]                # share of precipitation that fell as snow, 0..1
cloud_cover = [ ... ]               # mean cloud cover, 0..1
rel_humidity = [ ... ]              # mean relative humidity, 0..1
wind_dir_deg = [ ... ]              # dominant direction the wind comes FROM, degrees from north
wind_speed_ms = [ ... ]             # mean daily maximum wind speed at 10 m, m/s
```

`min_temp_c` and `max_temp_c` apply whenever `[weather]` is present, also without `[weather.real]` (then
they clamp the climate class values). Without `[weather]`, no clamp and no override is generated, so the
script of an existing project does not change (decided 2026-12-12, the designer's recommendation; check). Validation: each array has 12 finite values in range; `min_temp_c < max_temp_c`.

### Fetching (`naves weather fetch`, `naves fetch`)

- One request to the Open-Meteo historical API (`/v1/archive`) at `area.center_lat/lon`, daily values
  1991-01-01 to 2020-12-31:
  - `temperature_2m_max`, `temperature_2m_min`,
  - `precipitation_sum`, `snowfall_sum`,
  - cloud cover mean, relative humidity mean,
  - `wind_speed_10m_max`, `wind_direction_10m_dominant`.
- The model is ERA5-Land where it has the variable (temperatures, 11 km), ERA5 otherwise. The response's
  `elevation` becomes `ref_elevation_m`.
- Aggregation per calendar month:
  - temperatures and cloud, humidity and wind speed values: means;
  - `wet_days`: the share of days with at least 1 mm;
  - `snow_share`: snowfall water equivalent over precipitation;
  - `wind_dir_deg`: the circular mean of the daily dominant directions, weighted by wind speed.
- Follows the existing fetch code (`crates/naves-export/src/*_fetch.rs`): the `Http` trait seam, a
  size cap on the answer, a timeout, and an atomic write of `naves.toml`. `naves fetch` (fetch missing
  inputs) fetches the weather when `[weather.real]` is absent.
- An optional paid key comes from the environment (`NAVES_OPEN_METEO_API_KEY`, then the
  `customer-archive-api.open-meteo.com` host). It is never written to the project, logs or errors.
- The response parser handles untrusted input: no panics, checked sizes, NaN/null days skipped. It gets a fuzz
  target, and a month with too few valid days is an error.
- Attribution: CC BY 4.0, "Weather data by Open-Meteo.com", and the Copernicus notice
  ("Generated using Copernicus Climate Change Service information"). It goes into the manual's credits and the
  built mod's credits/readme, next to the existing data credits, and into the generated script's header comment.

### The map script

`mission_script` in `crates/naves-export/src/scripts.rs` grows; the class stays
`Naves_<world>_WorldData : <climate's WorldData>`. The values are baked into the script as literals (no
file read at run time).

- **`Init()`:** `super.Init()`. Then:
  - `m_MaxTemps` and `m_MinTemps` from the table, converted to the reference height (below);
  - sunrise and sunset for January and July, and `m_LongestDayOfYear`, computed by Náves from the latitude
    (in Rust, at build time);
  - `m_TemperaturePerHeightReductionModifier = 0`, since our override does the height.

  Keep vanilla's `cfggameplay.json` override of the temperature arrays: when the admin's arrays are
  present, they win. The builder checks how vanilla applies them, so that ours are not set after theirs.
- **Height, `GetBaseEnvTemperatureAtPosition(pos)` override:**
  - real height `h = pos[1] / scale.height` (the scale is a literal);
  - `T = T_ref(time) − Γ × (h − ref_elevation_m) / 100`, where `T_ref` is the vanilla curve
    (`m_EnvironmentTemperature`);
  - `Γ` lies between the dry-adiabatic 0.98 °C/100 m and the moist-adiabatic rate, which the script
    computes from the current temperature (≈0.45 warm, ≈0.75 at −20 °C). The weight is the humidity: the
    larger of the month's mean relative humidity (scaled so that a typical month sits near the real mean
    environmental lapse of ~0.65) and the current overcast.
  - The result is clamped to `[min_temp_c, max_temp_c]`. `GetBaseEnvTemperature()` is clamped the same way.
  - The exact weighting is the builder's to tune. The check is that a dry clear day cools by about
    1 °C/100 m, a saturated overcast one by about 0.5, and a typical day by about 0.65.
- **Weather chances:** before each overcast forecast, set `m_WeatherDefaultSettings.m_ClearWeatherChance` /
  `m_BadWeatherChance` from the current month's `wet_days` and `cloud_cover`, then call `super`. The mapping is
  the builder's, with one target: over a simulated month, the share of time with bad weather (rain or snow)
  matches `wet_days` to within about ±10 percentage points. A script-side or Rust-side simulation of the
  chance logic is enough to show it.
- **Rain or snow:** after `super`, decide by the temperature at the reference height (`T_ref` now):
  - below 0 °C: snow (snowfall thresholds from rain's, rain off);
  - above 2 °C: rain;
  - between them: the month's `snow_share` decides.

  This is needed because `Enoch`'s machine turns snowfall off on every change. `SakhalData` and
  `NasdaraData` have machines of their own (Sakhal's snowfall and thundersnow, Nasdara's sandstorm): the
  builder studies all three and applies the same rules after `super` in each, so that the result follows the
  table under every climate. Nasdara's sandstorm stays as the class runs it.
- **Wind:** override `CalculateWind` to draw the direction around the month's `wind_dir_deg` (± a spread) and
  the magnitude around `wind_speed_ms`, still scaled by the weather type the machine chose. Also
  `SetWindMaximumSpeed` from the month's speed. The game's wind angle convention (`Weather.WindDirectionToAngle`)
  must be checked against "comes from, degrees from north".
- **Unchanged:** fog, sun exposure, buildings, liquid temperatures, the music and Nasdara's sandstorm all keep
  the climate class's values.

### Documentation, changelog, tests

- The manual gets a weather page (what the table is, the fetch, the non-commercial note, the limits, what
  the game cannot do), plus `project-file.md`, `cli.md` and `credits.md`. The CHANGELOG gets a line.
- Tests (red first):
  - the aggregation on synthetic daily series (including circular direction means and missing days);
  - the parser and its fuzz seeds;
  - the fetch against a fake `Http`;
  - the project round trip and validation;
  - the generated script: literals, clamping and the sun times for known latitudes. Vanilla `WorldData` is not
    in the repo, so the script itself is checked by compiling it in a game test (`#[ignore = "needs DayZ"]`).
- Game check (ask the maintainer first, as usual): a Berchtesgaden build on a local server, once per
  climate (`temperate`, `cold`, `dry`) with the same table.
  - The temperature at valley and summit matches the table and the lapse.
  - Snowfall appears on an `Enoch`-based world. Settled 2026-12-12: the maintainer confirmed that snowfall works
    on Livonia, so the inherited config has the effect; the check only confirms that our script turns it on.
  - The weather changes as configured.

## What is left to the builder

- Exact field names, units in names, the TOML layout.
- The weighting of the lapse, the chance mapping and the wind spread, within the targets above.
- Which Open-Meteo model parameter gives ERA5-Land temperatures and ERA5 for the rest. Requests stay within
  the free rate limits.
- Whether the GUI shows the table read-only, and an MCP tool for the fetch (match what `dem fetch` has).

## Later

- Our own weather engine on top of this table:
  - Foehn: a state with strong wind from the typical direction, a clear sky and warm, dry descent of about 1 °C/100 m;
  - inversions and valley fog seas on clear winter nights;
  - alpine afternoon thunderstorms;
  - day-to-day variation and real extremes, where the limits start to matter;
  - snow on peaks with rain in the valley, as far as the global weather allows.
- NASA POWER as a second source with no use restriction.
- Monthly water temperatures.
