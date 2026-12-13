<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The real weather in the game: results of the check

Task 8 of `docs/superpowers/plans/2026-12-12-naves-weather.md`, run on 2026-12-12 against DayZ Server 1.30 with
copies of the Berchtesgaden example (terrain size 2048, scale 1:2, height scale 0.5) under `/var/tmp`. The servers
ran in their own trees on free ports with a probe in the tree's copy of `init.c` that printed, every 20 s of real
time, the date, `GetBaseEnvTemperature()`, overcast, rain, snowfall, `GetWind()` and
`GetBaseEnvTemperatureAtPosition()` at 600, 1375 and 2700 m of real height, in the valley (Königssee, 579 m) and on
the Watzmann (2498 m). The script also logged each `WeatherOnBeforeChange` and its wind choice (scratch build only).

## Summary

| Check | Result |
|---|---|
| `make check` | green on 6645763 (coverage 93.96 %), the fix below adds one test |
| fetch and table | pass, see *The table* |
| script compiles, all three climates | pass: no script errors in the RPT or `script_*.log` with `temperate`, `cold` and `dry` |
| temperatures at the reference height | pass: the game's value is the vanilla day curve over the table's minimum and maximum, to 0.01 °C |
| lapse with height | pass: 0.78 °C per 100 m in January, 0.53 to 0.56 °C per 100 m in July |
| snowfall in a cold month | pass after a fix: snowfall rose to 0.25 (cold climate) and 0.50 (temperate) |
| `GetWind()` and `wind_dir_deg` | pass: no sign flip needed |
| `RAIN` and `SNOWFALL` events with the other's limits at (0, 0) | pass: both arrive |
| a rain↔snow flip starts precipitation | pass: snow 0.50 → rain 0.41 after the change to July |
| two fetches in a row under the free rate limit | **fail**: the second fetch right after the first was refused; one a minute later passed |
| share of bad weather against `wet_days` | pass within ±10 points (worst 6), simulated; no tuning |

## The table

`naves weather fetch` for 47.6000 N, 12.9000 E answered 10958 days from `era5_land` and from `era5` and wrote the
table with the reference height 1375 m (the mean height of the ERA5-Land cell, not of the place):

- January `t_min_c` −10.9 °C, `t_max_c` −1.8 °C: well below 0.
- July `t_max_c` 17.7 °C at 1375 m. The plan expected "the low twenties"; that holds in the valley, not at the
  reference height: the game gives 18.4 °C at 600 m at noon and the afternoon peak there (16:00) is about 22 °C.
  The table is right; the plan's expectation did not take the reference height into account.

## Temperatures

The game takes `m_MinTemps`/`m_MaxTemps` through vanilla `WorldData.CalcBaseEnvironmentTemperature`: from the
minimum at sunrise to the maximum at three quarters of the daylight, then down to the evening value. Its month index
is `month + day / 32` and it interpolates towards the **next** month, so on the 15th a month's value is already half
way to the next one's. Measured against that curve:

| Date, time | Game at 1375 m | Vanilla curve over the table |
|---|---|---|
| 15 January 06:42 (before sunrise) | −10.07 °C | night towards the minimum (−10.9 / −9.5) |
| 15 January 12:00 | −4.08 °C | −4.08 °C |
| 15 July 12:00 | 14.35 °C | 14.35 °C |

Lapse with height (`GetBaseEnvTemperatureAtPosition`):

| Date | 600 m | 1375 m | 2700 m | per 100 m |
|---|---|---|---|---|
| 15 January 06:42 | −4.03 | −10.07 | −20.00 (the `min_temp_c` clamp) | 0.78 |
| 15 January 12:00 | 1.47 | −4.08 | −13.57 | 0.72 |
| 15 July 12:00, temperate | 18.44 | 14.35 | 7.34 | 0.53 |
| 15 July 12:00, dry | 18.69 | 14.35 | 6.93 | 0.56 |

The terrain points agree: the valley floor (289.6 m of map height) reads 0.1 °C above the 600 m point, the
Watzmann point (1249 m of map height) 1.1 °C above the 2700 m point.

## Snowfall and the fix

The first temperate run in January rained instead of snowing. The script's first choice of rain or snow came
with the first overcast change, and it used the temperature the `WorldData` constructor had computed before the
server set its date: 8.8 °C, against −10.1 °C a minute later. The choice then held until the next overcast change,
often for most of an hour. Fixed in ea66ddc: the first choice computes the temperature again first (test
`the_first_precipitation_choice_takes_the_temperature_anew`). With the fix the log shows
`first choice T=-4.08 snow=1` and snowfall rose to 0.50 under overcast 0.85; the cold climate snowed at 0.25.

## Events and the flip

With rain limits at (0, 0) a `RAIN` event arrived (snow mode, temperate and cold), and with snowfall limits at (0, 0)
a `SNOWFALL` event arrived (rain mode, the run before the fix). For the flip the probe held overcast at 0.85, let the
January snow build up to 0.50, set the date to 15 July 12:00 and asked for the next overcast change: that change
chose rain (14.3 °C), set the limits to rain 0..1 and snow 0..0, and rain rose to 0.41 within a minute while snowfall
went to 0.

## Wind

`GetWind()` is the vector the wind blows **to**, the same as `wind_to_vector`. January's wind comes from 205° (to
25° east of north, vector 0.43, 0.90); the game's wind settled at (1.15, 1.65) and (0.61, 0.70) in two runs, 35° and
41°. July's comes from 279° (to 99°); the game's was (0.93, −0.58), 122°. All differences are inside the script's
random spread of ±0.4 rad (±23°). No flip.

## Rate limit

Each fetch asks for 30 years of daily values twice: 2 variables of `era5_land` and 6 of `era5`. By Open-Meteo's
rule (a call with more than 14 days or more than 10 variables counts as several) each request weighs about
10958 / 14 ≈ 783 calls, a fetch about 1570. The free limits are 600 calls a minute, 5000 an hour and 10000 a day.
The API does not report the weight in its answer; the numbers are this estimate.

- fetch 1: passed.
- fetch 2, at once: refused, "Open-Meteo rate limit reached, try again in a minute".
- fetch 3, a minute later: passed.

So two fetches in a row do **not** stay under the limit, and three fetches an hour, six a day, are all the free API
allows. The refusal is clean and says what to do. Whether to wait and retry on its own, or to ask for fewer days, is
for the maintainer.

## Share of bad weather

Weather changes run in real seconds: with `serverTimeAcceleration = 64` the game clock ran 64 times faster and the
overcast still moved at its normal pace, so a month of game time is a month of real time. The check therefore used a
port of the vanilla overcast machine (`EnochData`, the `temperate` climate) with the table's chances, 20 months of
30 days per month, and counted the time with overcast above the rain threshold 0.6:

| Month | `wet_days` | chances (clear, bad) | bad share | difference |
|---|---|---|---|---|
| 1 | 0.44 | 29, 47 | 0.45 | +0 |
| 2 | 0.49 | 27, 41 | 0.49 | +0 |
| 3 | 0.55 | 26, 34 | 0.54 | −2 |
| 4 | 0.54 | 28, 36 | 0.51 | −3 |
| 5 | 0.65 | 21, 21 | 0.62 | −4 |
| 6 | 0.69 | 17, 17 | 0.66 | −2 |
| 7 | 0.69 | 18, 18 | 0.65 | −4 |
| 8 | 0.61 | 27, 27 | 0.55 | −6 |
| 9 | 0.54 | 26, 35 | 0.53 | −1 |
| 10 | 0.45 | 27, 46 | 0.47 | +2 |
| 11 | 0.45 | 25, 46 | 0.48 | +3 |
| 12 | 0.48 | 27, 42 | 0.49 | +1 |

All within ±10 points (worst 6), so `weather_chances` stays as it is. "Bad" here is overcast above the threshold,
not rain on the ground: a wet day of ERA5 is a day with at least 1 mm.

## Open

- The rate limit (above). Decided 2026-12-13 by the maintainer: a refused fetch waits a minute and tries once more
  (882e8c2).
- Vanilla interpolates a month towards the next one from its first day, so the table's January shows on about the
  1st of January and the 15th is half way to February. Decided 2026-12-13 by the maintainer: the months stay as
  vanilla has them, no shift.
- The share of bad weather was simulated, not watched over a month of real time.
