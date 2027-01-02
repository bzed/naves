<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Weather

A map without a `[weather]` section has the weather of its climate: Livonia's year on a temperate map, Sakhal's on a
cold one and Nasdara's on a dry one. A `[weather]` section replaces those numbers with the year of the real place the
map comes from: its monthly temperatures, how often it rains or snows, and where the wind comes from. Every build
says in one line whose temperatures a map without `[weather.real]` has — for a dry map *The map has the temperatures
of Nasdara; `naves weather fetch` fetches the real ones of its place* — since "dry" covers a desert and a mild coast
alike. The section is
absent from a new project. `naves fetch` fetches the weather along with the other missing inputs, `naves weather
fetch` fetches only the weather, and **Get missing data** in the editor does the same as `naves fetch`; a project whose
table you edit by hand or take from another source needs no fetch. A map of a made-up place is better off without the
table: it keeps the vanilla weather of its climate. `naves fetch` and Get missing data add the table whenever it is
missing, so delete `[weather.real]` again after them to keep the vanilla weather.

The fields of the section are in [Project file](project-file.md#weather) and `naves weather fetch` in
[Command line](cli.md#naves-weather-fetch). This page says what the game does with the values.

## The table

The table is a block of twelve values per month, January first, in `naves.toml` under `[weather.real]`: the mean daily
maximum and minimum temperature, the share of the days with at least 1 mm of rain, the share of the precipitation
that falls as snow, the cloud cover, the relative humidity, the mean wind direction, and the mean of the **daily
maximum** wind speed. They are the mean of the reference period **1991 to 2020** at the centre of the map.

`naves weather fetch` writes the table from [Open-Meteo](https://open-meteo.com/), and so do `naves fetch` and the
editor's **Get missing data** when a project has none. Every value stays editable: a fetch writes
the whole block, so an edit survives until the next fetch. A project can also do without a fetch and hold values from
another source; only the field rules are checked (`12` values per table, the ranges of
[Project file](project-file.md#weatherreal)).

The free Open-Meteo API is **for non-commercial use only**, and it rate limits: about three fetches an hour. A fetch that is refused waits a minute and tries once more.
With a paid subscription, put the key
into `NAVES_OPEN_METEO_API_KEY`: it is read from that variable and nowhere else, and it never reaches the project file,
a log line or an error message. A map whose table comes from the fetch carries two notices, `Weather data by
Open-Meteo.com (https://open-meteo.com/), CC BY 4.0` and `Generated using Copernicus Climate Change Service information
<year>`; one with a table from another source carries `Weather data: <source>` instead (see
[Credits](credits.md#weather-data-open-meteo-and-era5)).

## The limits

`weather.min_temp_c` (−20 °C by default) and `weather.max_temp_c` (30 °C) bound the **base** temperature of the map:
the value the table, the month and the height give, whatever the time of day. The script clamps the base temperature
to them, and that value is what reaches the player, an item, a fireplace and a thermometer. A project without a
`[weather]` section has the temperatures of the game's own `WorldData` for its climate; a dry one is bounded all the
same, by the two default limits, because Nasdara's summer days are far above them.

The upper limit is where a resting player in light clothes starts to overheat: the game's scripts build the heat
comfort of the air alone as `(T − 24) / 40`, and the first heat warning comes at 0.15, which is 30 °C. The months of
the table are not cut at it: up to 5 °C under the limit a month keeps its value, and above that it comes down towards
the limit (`knee + 5 · (1 − exp(−(T − knee) / 5))` with `knee = max_temp_c − 5`), so a July of 38.4 °C comes to
29.7 °C and stays warmer than June. Where your two limits lie less than 10 °C apart, half of that distance counts
instead of the 5 °C. The night of a month goes through the same function and stays below its day. A
`max_temp_c` you set yourself counts the same way.

The game then adds its own effects on top of that base: cloud cover, wind and fog change what a player and a
thermometer read, so a reading can lie a few degrees beyond the limits of the map, especially at night under a clear
sky or at noon in the sun. The limits say what the map itself gives, not what every instrument shows.

They exist because a real value can be a bad day of play. The game itself scales heat comfort between **−20 °C** and
**70 °C** (`GameConstants.ENVIRO_LOW_TEMP_LIMIT`, `ENVIRO_HIGH_TEMP_LIMIT`), so a temperature outside that range
changes nothing a player feels, and the game's own maps stay well inside it: Sakhal ships winter nights at −10 °C and
Nasdara July days at 38.4 °C plus up to 8 °C in the sun. A valley of −35 °C in January, or a summit of 45 °C, is a
number to let the limits cut instead of shipping it. Raising `max_temp_c` above 30 is a choice about play, not about
the data.

## Height

A map spans real height, and the temperature falls with it: about **1 °C per 100 m** in dry air and about **0.5 °C per
100 m** in saturated air, because the water that condenses on the way up gives its latent heat back. The script
computes the rate of the moment from the current temperature and the humidity of the month, and uses the higher of
that humidity and the current cloud cover.

Two values make it work:

- **`weather.real.ref_elevation_m`** is the height the table belongs to: the height of the point Open-Meteo was asked
  about, downscaled by it from a 90 m terrain model. It is not the mean height of the map, so a map whose centre is a
  valley starts from the valley's values and cools its summits from them, as the real place does.
- **`scale.height`** turns the game's heights into real metres: the script divides a position's `y` by it, so a map
  with `scale.height = 0.5` (the default, which keeps a 2 000 m mountain at half its real height) gets the lapse of its
  real height, not of the compressed one.

Fog, sun exposure and the temperature inside a building keep the values of the climate; only the base temperature and
its height term come from the table.

## The weather

The table drives the weather under **every** climate: the temperatures, the sunrise and sunset (from the latitude),
the chances of clear and bad weather, whether rain or snow falls, and the wind. The climate keeps what it is there for:
the world class and with it the sky, the weather stages and the ocean (`Enoch`, `Sakhal`, `Nasdara`), the ground
materials, the music, and Nasdara's **sandstorm**, which the script leaves to the class that owns it. A dry map's wind
stays below the 18 m/s at which Nasdara starts a sandstorm, so a table never starts one on its own.

- **Chances:** before each overcast forecast the script sets the month's chance of clear and of bad weather, from the
  wet days and the cloud cover of that month. Vanilla's weather machines also force about 5 % of their draws to bad
  weather, and step the chances by how long the current weather has lasted, so the share of rainy time over a month is
  near `wet_days` but not equal to it.
- **Rain or snow:** below 0 °C it snows, above 2 °C it rains, and in between the month's `snow_share` decides. This is
  needed because each vanilla machine fixes its own limits: a temperate map never snows, a cold one always snows. The
  script sets the rain and snowfall limits after every step of the machine, so the decision stands. Rain or snow is
  decided again at each change of the cloud cover, so it can lag behind a quick change of temperature.
- **Wind:** the direction comes from the month's `wind_dir_deg` (the direction the wind comes **from**, 0 is north),
  with a little spread, and the speed from `wind_speed_ms`, faster in bad weather and slower in clear weather.

## What the game cannot do

- **No weather regions.** Overcast, rain, snowfall, fog and wind are one value for the whole map, synchronised from
  the server. A map cannot have rain in one valley and sun on the next ridge.
- **No Foehn, no inversion, no valley fog sea.** The table gives the mean of a month; the game draws the days from it
  in its own way. A distinct weather situation of a place (the alpine Foehn, the fog that fills a basin on a clear
  winter night) needs a weather engine of its own, which the table prepares but does not bring.
- **No day-to-day and no extremes.** Every day of a month has the same temperature curve, and the mean of a month
  never produces its coldest night.
- **Some climate quirks give way to the table.** Rain and snowfall follow the table under every climate, so a cold
  map rains in a warm month, and a dry map is no longer capped at light rain. Sakhal's fog that follows its snowfall
  does not run.
- **No weather that differs from the server's.** A client with the mod sees what the server's table says.

## An admin's cfggameplay.json still wins

A server with `enableCfgGameplayFile = 1` may hold its own twelve monthly temperatures in `cfggameplay.json`
(`EnvironmentMinTemps`, `EnvironmentMaxTemps`). The script checks them and, when they are there, leaves the map's
`m_MinTemps` and `m_MaxTemps` as the game's own weather machine set them, as vanilla does: the admin's numbers are the
ones players feel. The limits of the table still apply on top of them, so a `cfggameplay.json` colder than
`min_temp_c` is cut at it.
