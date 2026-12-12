<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Real Weather Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A map built by Náves gets the real weather of its place: monthly temperatures, humidity-dependent
cooling with height, weather chances, rain or snow and wind from a table that `naves weather fetch` fills from
Open-Meteo, all applied by the map's own script.

**Architecture:** The table lives in `naves.toml` (`[weather]`, type in `naves-core`). Pure maths (aggregation of
daily data, sun times, the mapping to game parameters) lives in `naves-core::weather`. The network fetch
lives in `naves-export::weather_fetch`, built on the existing `Http` trait. The Enforce Script in
`naves-export::scripts` subclasses the climate's vanilla `WorldData`, calls `super` and adjusts. Without
`[weather]` the generated script is byte-for-byte today's.

**Tech Stack:** Rust 1.99 (edition 2024), serde + toml, serde_json (already a dependency of naves-export),
`ureq` via the existing `Http` trait, Enforce Script (DayZ 1.30).

**Spec:** `docs/superpowers/specs/2026-12-12-weather-design.md` (read it first; this plan argues from it).

## Global Constraints

- Follow `AGENTS.md` and the `linux-basics` skill. Every cargo run is
  `nice -n 19 ionice -c3 systemd-run --user --scope -p MemoryMax=24G -p CPUQuota=1200% cargo … ` with
  `CARGO_BUILD_JOBS=12`. Temp files go under `/tmp` or `/var/tmp`, never `$HOME`.
- Test first (red, then green). Integration tests in `crates/*/tests/`. No network in tests. Fixed seeds.
- Library code: no `unwrap`/`expect`/`panic!`/indexing on untrusted data, checked casts, `thiserror` errors,
  `tracing` not `println!`, no float `==`. Silence a lint only with `#[expect(…, reason = "…")]`.
- New files carry the SPDX header (`AGPL-3.0-or-later`, `2026 Bernd Zeimetz <bernd@bzed.de>`).
- Every user-visible change adds a `CHANGELOG.md` line under `## [Unreleased]` and updates `docs/manual/` in the
  same commit. CLI help and manual agree.
- Defaults, verbatim from the spec: `min_temp_c = -20.0`, `max_temp_c = 38.0`. Reference period
  1991-01-01 to 2020-12-31. A wet day has at least 1 mm of precipitation. Dry-adiabatic lapse 0.98 °C/100 m.
- Without a `[weather]` section, `mission_script` returns exactly what it returns on `main` today.
- Clean-room: the generated script never copies a body from vanilla `Enoch.c`/`Sakhal.c`/`Nasdara.c`/
  `ChernarusPlus.c`. It subclasses, calls `super`, and adds our own logic.
- Admin overrides win: if `CfgGameplayHandler.GetEnvironmentMinTemps()`/`MaxTemps()` hold 12 values, the
  script leaves `m_MinTemps`/`m_MaxTemps` as vanilla set them.
- Attribution, verbatim: `Weather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0` and
  `Generated using Copernicus Climate Change Service information <fetched_year>`. The free Open-Meteo API is for
  non-commercial use only; the manual says so.
- The API key comes only from `NAVES_OPEN_METEO_API_KEY`. It is never written to the project, the build, a log
  or an error message.
- Commits: conventional prefixes, one logical change each, `make check` green before a push. Implementers add no
  AI attribution trailer; the controller amends attribution where needed.
- Tests never compare floats with `==` (`clippy::float_cmp` runs on tests too): use a tolerance of 1e-9 unless a
  step names another.
- Errors in `naves-core` are `ProjectError` / `thiserror` types, never `String`.

## Deviations from the spec (decided while planning)

- **No `SetWindMaximumSpeed` from the table.** Vanilla resets it to 20 m/s on every call, so ours would not
  last; the month's speed goes into `CalculateWind` instead.
- **`RAIN` and `SNOWFALL` events are handled without `super`.** Sakhal loses its snowfall-driven `CalculateVolFog`
  (fog stays at its limits, which Sakhal sets to 0 anyway), and Nasdara's rain cap of 0.3 is lifted. Real data
  decides.
- **The ±10-point `wet_days` check is done in the game (Task 8),** not in a Rust simulation: simulating the
  vanilla chance logic in Rust would mean re-implementing Bohemia's code.
- **`ref_elevation_m` is the height of the requested point.** Open-Meteo downscales its temperatures to it with a
  90 m DEM. It is not the grid cell's mean height, as the spec comment said.
- **`[weather.real]` also stores `fetched_year`,** so that the Copernicus notice carries the year of the fetch.

## Findings the tasks rely on (from the vanilla 1.30 scripts and DeerIsle)

| | ChernarusPlus | Enoch (temperate) | Sakhal (cold) | Nasdara (dry) |
|---|---|---|---|---|
| height factor per m | 0.012 | 0.01 | 0.02 (base) | 0.005 |
| rain limits set in `WeatherOnBeforeChange` | — | — | `GetRain().SetLimits(0,0)` (never rains) | `GetRain().SetLimits(0,0.3)` |
| snowfall limits | `(0,0)` every call | `(0,0)` every call | `(0,1)`, `SetSnowfallThresholds(m_SnowfallThreshold,1,60)` | `(0,0)` every call |
| precipitation handled in the switch | `RAIN` | `RAIN` | `SNOWFALL` | `RAIN` |
| specials | — | — | thundersnow | sandstorm (`StartSandstorm`), fog limits 0 |

- Each class re-applies its limits at the top of **every** `WeatherOnBeforeChange` call. So our limits must be
  re-applied **after every `super` call**.
- `CalculateWind(int newWeather, bool suddenChange, out float magnitude, out float direction)` is protected and
  overridable. The four classes use hard-coded direction ranges in radians.
- Temperature reaches the player, items, fireplaces and thermometers through
  `WorldData.GetBaseEnvTemperatureAtPosition(vector pos)`, via `GetBaseEnvTemperatureAtObject` and `GetTemperature`.
  `Environment.GetTemperatureHeightCorrection()` is only used for the debug display.
- **DeerIsle** (workshop 1750506510, `JMC_EG/Scripts`; read for ideas only, no code taken):
  - It sets its temperature zones in a `modded class Environment`. `GetEnvironmentTemperature` adds fixed
    offsets when the player is within a radius of a point (Arctica −58 °C within 5 km, the archipelago +10 °C).
  - That only reaches the **player**: items, fires and thermometers still read the unmodified `WorldData`
    value, so they disagree with what the player feels.
  - Its `DeerisleData : WorldData` is a full copy of a vanilla machine with other numbers, including a
    `CalculateWind` with its own ranges.
  - We do it in `WorldData.GetBaseEnvTemperatureAtPosition` instead, so every consumer agrees and the later
    weather engine (Foehn, zones) has one place to hook in.

## Review Focus

1. **A project at a high-latitude place (polar day or night)**, where the sunrise maths has no solution. Expected: the
   half day clamps to 0.25..11.75 h, the build still succeeds and the script compiles. Test in Task 2
   (`sun_times_polar_clamps`).
2. **Open-Meteo answers with `null` days or a short series** (a model gap, a coastal cell). Expected: nulls are skipped;
   a month with fewer than 300 valid days in 30 years is an error naming the month and the variable. Tests in Task 3
   (`aggregate_skips_nulls`, `aggregate_too_few_days_errors`).
3. **The user hand-edits the table into nonsense** (11 values, `wet_days = 1.5`, NaN, `min_temp_c >= max_temp_c`).
   Expected: loading the project fails with a message naming the field. Test in Task 1 (`weather_validation_rejects`).
4. **The `climate` setting changes after the fetch** (temperate to cold). Expected: the same table still drives
   the weather, the class name changes, and the script still re-applies the limits after `super`. Test in Task 6
   (`script_real_weather_every_climate`).
5. **A project file without `[weather]`, from before this change.** Expected: it loads, saves without a
   `[weather]` section, and builds the identical script. Tests in Task 1 (`project_without_weather_roundtrips`)
   and Task 6 (`script_without_weather_unchanged`).

---

### Task 1: The weather table in the project file

**Files:**
- Create: `crates/naves-core/src/weather.rs` (types, defaults, validation; the maths comes in Tasks 2–3)
- Modify: `crates/naves-core/src/lib.rs` (add `pub mod weather;`)
- Modify: `crates/naves-core/src/project.rs` (field on `Project`, call validation from `Project::validate` at
  ~line 507, set `weather: None` in the test/default constructor at ~line 315)
- Test: `crates/naves-core/tests/weather.rs`, `crates/naves-core/tests/project.rs`
- Docs: `docs/manual/src/project-file.md` (the `[weather]` section), `CHANGELOG.md`

**Interfaces:**
- Produces (in `naves_core::weather`):
  ```rust
  pub const DEFAULT_MIN_TEMP_C: f64 = -20.0;
  pub const DEFAULT_MAX_TEMP_C: f64 = 38.0;
  pub type Monthly = [f64; 12];

  #[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
  #[serde(deny_unknown_fields)]
  pub struct WeatherSettings {
      #[serde(default = "default_min")] pub min_temp_c: f64,
      #[serde(default = "default_max")] pub max_temp_c: f64,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub real: Option<RealWeather>,
  }
  #[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
  #[serde(deny_unknown_fields)]
  pub struct RealWeather {
      pub source: String,         // provenance; shown in the manual/CLI, NEVER printed into the script
      pub fetched_year: u16,      // year of the fetch, for the Copernicus notice
      pub lat: f64, pub lon: f64, // the point Open-Meteo answered for; the script's sun times use this lat
      pub ref_elevation_m: f64,
      pub t_max_c: Monthly, pub t_min_c: Monthly,
      pub wet_days: Monthly,      // 0..=1
      pub snow_share: Monthly,    // 0..=1
      pub cloud_cover: Monthly,   // 0..=1
      pub rel_humidity: Monthly,  // 0..=1
      pub wind_dir_deg: Monthly,  // 0..360, direction the wind comes FROM
      pub wind_speed_ms: Monthly, // >= 0
  }
  impl WeatherSettings { pub(crate) fn validate(&self) -> Result<(), ProjectError>; } // ProjectError::Invalid, message starts "weather."
  impl Default for WeatherSettings { /* -20, 38, None */ }
  ```
- `Project::with_value(path, value)` (the MCP `project_set` / GUI agent path): it must **not** insert a default
  `weather` entry the way it does for other sections. That would turn `None` into `Some` on every
  `project_set` and change the script. Insert `{"min_temp_c": -20.0, "max_temp_c": 38.0}` only when `path`
  starts with `weather`.
- Produces on `Project`:
  `#[serde(default, skip_serializing_if = "Option::is_none")] pub weather: Option<WeatherSettings>`, after `ground`.

- [ ] **Step 1: Write the failing tests**
  - In `crates/naves-core/tests/weather.rs`:
    - `weather_defaults`: parse `[weather]` with nothing in it. Expected: `min_temp_c == -20.0`,
      `max_temp_c == 38.0`, `real.is_none()` (compare floats with `(a - b).abs() < 1e-9`).
    - `weather_validation_rejects`: `validate()` returns `Err` naming the field for each case:
      - `min_temp_c = 10, max_temp_c = 5`;
      - `wet_days[3] = 1.5`;
      - `t_max_c[0] = NaN`;
      - `wind_dir_deg[0] = 360.0`;
      - `wind_speed_ms[0] = -1`;
      - `rel_humidity[0] = -0.1`;
      - `t_min_c[6] > t_max_c[6]`;
      - a non-finite `ref_elevation_m`;
      - a non-finite `min_temp_c`;
      - `lat = 91` and `lon = -181`;
      - an empty `source`, a `source` with a newline or control character, and a `source` over 500 characters
        (the same rules as `ImageryFile::validate`).
    - A TOML array of 11 values fails to load: serde's error is enough.
  - In `crates/naves-core/tests/project.rs` (the file builds projects from the TOML string `base()`, with
    `Project::parse` and `Project::save(dir)` into a `TempDir`; there is no fixture file):
    - `project_without_weather_roundtrips`: `Project::parse(&base())` has `weather.is_none()`, and the text
      `save` writes contains no `[weather`.
    - `with_value_keeps_weather_none`: `with_value("scale.height", …)` leaves `weather == None`;
      `with_value("weather.max_temp_c", 30)` gives `Some` with `min_temp_c` -20 and `max_temp_c` 30.
    - Any new seed for the `project_parse` fuzz corpus must be an **invalid** one (`project_parse_seeds`
      accepts only the seed named `roundtrip` as valid).
    - `project_with_weather_roundtrips`: full `RealWeather` values survive save and load.
    - `project_invalid_weather_fails_to_load`: the load error message names the field.

- [ ] **Step 2: Run them, expect failure**
  - Run: `cargo test -p naves-core --test weather --test project --locked`
  - Expected: compile errors (`weather` module missing).

- [ ] **Step 3: Implement** the types above. `Project::validate` calls `weather.validate()` and maps the
  error through the existing `invalid(...)` helper with the prefix `weather.`.

- [ ] **Step 4: Run them, expect pass.** Then run `cargo test -p naves-core --locked`: everything passes.

- [ ] **Step 5: Docs and commit**
  - `project-file.md`: the `[weather]` section, every field, its unit and range; the note that the section is
    absent by default and that `naves weather fetch` writes `[weather.real]`.
  - CHANGELOG: `- The project file takes a [weather] section: temperature limits and a table of real monthly weather.`
  - `git commit -m "feat: a weather table in the project file"`

---

### Task 2: Derived values (sun times, lapse, weather chances)

Pure functions the script generator turns into literals. Keeping them in Rust makes them testable; the script
only carries the numbers they produce and a small run-time formula for the lapse.

**Files:**
- Modify: `crates/naves-core/src/weather.rs`
- Test: `crates/naves-core/tests/weather.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct SunTimes { pub sunrise_jan: f64, pub sunset_jan: f64, pub sunrise_jul: f64, pub sunset_jul: f64,
                        pub longest_day_of_year: u16 }
  pub fn sun_times(lat_deg: f64) -> SunTimes;
  pub fn moist_lapse_per_100m(temp_c: f64) -> f64;
  pub fn lapse_per_100m(temp_c: f64, humidity: f64) -> f64;
  pub fn humidity_baseline(rel_humidity: f64) -> f64;
  pub struct Chances { pub clear: u8, pub bad: u8 }
  pub fn weather_chances(wet_days: f64, cloud_cover: f64) -> Chances;
  pub fn wind_to_vector(from_deg: f64) -> (f64, f64); // unit vector the wind blows TO: (x east, z north)
  ```

- [ ] **Step 1: Write the failing tests**
  - `sun_times_equator`: `sun_times(0.0)`. Expected: all sunrises within 0.15 h of 5.94, all sunsets within
    0.15 h of 18.06.
  - `sun_times_berchtesgaden`: `sun_times(47.63)`. Expected, within 0.05 h: `sunrise_jan` 7.79, `sunset_jan`
    16.21, `sunrise_jul` 4.01, `sunset_jul` 19.99. Also `longest_day_of_year == 172`.
  - `sun_times_south`: `sun_times(-34.0)`. Expected: `sunrise_jan < sunrise_jul` and `longest_day_of_year == 172`.
    Vanilla uses the field as "the day the Jul values apply", so it is 172 in both hemispheres.
  - `sun_times_polar_clamps`: `sun_times(80.0)`. Vanilla divides by the day length, so the half day is clamped
    to 0.25..11.75 h. Expected: `sunrise_jul` 0.25, `sunset_jul` 23.75, `sunrise_jan` 11.75, `sunset_jan` 12.25,
    all within 1e-9. Nothing NaN.
  - `moist_lapse_values`: `moist_lapse_per_100m(20.0)` in 0.36..0.44, `(10.0)` in 0.45..0.55, `(0.0)` in
    0.57..0.67, `(-20.0)` in 0.80..0.90. Monotonically rising as the temperature falls.
  - `lapse_bounds`: `lapse_per_100m(t, 0.0)` within 1e-9 of 0.98. `lapse_per_100m(t, 1.0)` equals
    `moist_lapse_per_100m(t)`. For 0 < h < 1 the value lies between them.
  - `humidity_baseline_typical`: `lapse_per_100m(10.0, humidity_baseline(0.75))` is within 0.05 of 0.65 (the
    spec's "typical day").
  - `chances_bounds`: for a grid of `wet_days` and `cloud_cover` in 0..=1 step 0.1, `clear <= bad <= 100`.
    More wet days never lowers `100 - bad`; more cloud never raises `clear`.
  - `wind_vector_known`: `wind_to_vector(0.0)` (wind from north) is (0, −1), and `wind_to_vector(90.0)` (from
    east) is (−1, 0), within 1e-9. The script turns the vector into the game's angle with
    `Weather.WindDirectionToAngle`, so no angle convention is guessed; Task 8 checks the sign.

- [ ] **Step 2: Run them, expect failure.**
  - Run: `cargo test -p naves-core --test weather --locked`

- [ ] **Step 3: Implement**
  - `sun_times`:
    - declination ±23.44° (December solstice for "jan", June solstice for "jul");
    - `cos h = (sin(−0.833°) − sin φ sin δ) / (cos φ cos δ)`, clamped to [−1, 1];
    - half day `d = clamp(h/15, 0.25, 11.75)` hours; sunrise = 12 − d, sunset = 12 + d, in local solar hours;
    - `longest_day_of_year` = 172.
  - `moist_lapse_per_100m`: the saturated adiabatic lapse rate at 850 hPa,
    `Γd · (1 + Lv·rs/(Rd·T)) / (1 + Lv²·rs·ε/(cp·Rd·T²))`, with T in kelvin and
    - Magnus: `es = 6.112·exp(17.62·t/(243.12+t))` hPa, `rs = 0.622·es/(850 − es)`;
    - `Γd = 0.98 °C/100 m`, `Lv = 2501000.0`, `Rd = 287.0`, `ε = 0.622`, `cp = 1004.0`.
  - `lapse_per_100m(t, h) = 0.98 + (moist(t) − 0.98) · clamp(h, 0, 1)`.
  - `humidity_baseline(rh) = clamp((rh − 0.4)/0.5, 0, 1)`, which gives `lapse(10, hb(0.75)) ≈ 0.641`.
  - `weather_chances`:
    - `bad = round(100 − 100·clamp(wet_days · 1.2, 0, 0.9))`;
    - `clear = round(min(bad, 100·(1 − cloud_cover) · 0.8))`;
    - the values are a starting point, to be tuned in Task 8 against the in-game log (Enoch and Sakhal also force
      bad weather in about 5 % of the draws, `m_GlobalSuddenChance` 95);
    - clamp to 0..=100 before the cast, with
      `#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=100")]`.
  - `wind_to_vector(from)`: `(−sin(from), −cos(from))`, with `from` in radians.

- [ ] **Step 4: Run them, expect pass.**

- [ ] **Step 5: Commit** — `git commit -m "feat: sun times, lapse and weather chances from the weather table"`

---

### Task 3: Monthly normals from daily data

**Files:**
- Modify: `crates/naves-core/src/weather.rs`
- Test: `crates/naves-core/tests/weather.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct DailySeries {          // one entry per day, None where the source had null
      pub dates: Vec<(i32, u8, u8)>,   // (year, month 1..=12, day)
      pub t_max_c: Vec<Option<f64>>, pub t_min_c: Vec<Option<f64>>,
      pub precip_mm: Vec<Option<f64>>, pub snowfall_cm: Vec<Option<f64>>,
      pub cloud_cover_pct: Vec<Option<f64>>, pub rel_humidity_pct: Vec<Option<f64>>,
      pub wind_speed_max_ms: Vec<Option<f64>>, pub wind_dir_dominant_deg: Vec<Option<f64>>,
  }
  pub const MIN_VALID_DAYS_PER_MONTH: usize = 300;
  pub const SNOW_CM_PER_MM_WATER: f64 = 0.7;
  #[derive(thiserror::Error, Debug)]
  pub enum NormalsError { #[error("{variable}: only {valid} valid days in month {month} (need {needed})")] TooFew { … },
                          #[error("the daily series have different lengths")] Lengths }
  pub fn monthly_normals(days: &DailySeries, source: &str, fetched_year: u16, lat: f64, lon: f64,
                         ref_elevation_m: f64) -> Result<RealWeather, NormalsError>;
  ```

- [ ] **Step 1: Write the failing tests**, on synthetic 30-year series built in the test (seeded, no files):
  - `aggregate_means`: constant `t_max = 10 + month`. Expected: `t_max_c[m] == 10 + m + 1` within 1e-9.
  - `aggregate_wet_days`: every 4th day 5 mm, the rest 0.5 mm. Expected: `wet_days` ≈ 0.25 ± 0.01.
  - `aggregate_snow_share`: precipitation 10 mm with snowfall 3.5 cm. Expected: share 0.5 (3.5 / 0.7 = 5 mm
    of water out of 10).
  - Months without precipitation have `snow_share` 0.
  - `aggregate_wind_direction_circular`: days alternating 350° and 10° at equal speed. Expected: within 1° of
    0°, not 180°. Unequal speeds (350° at 10 m/s, 10° at 2 m/s) pull the result toward 350°.
  - `aggregate_wind_direction_never_360`: days at 359.9999999° and 0° give a result in `0.0..360.0`. After
    `rem_euclid`, map `d >= 360.0` to 0.0, since `(-1e-17f64).rem_euclid(360.0) == 360.0`.
  - `aggregate_percent_to_share`: cloud 60 % and humidity 80 % become 0.6 and 0.8.
  - `aggregate_skips_nulls`: 10 % of the days `None`. The results are unchanged.
  - `aggregate_too_few_days_errors`: every January `t_max` `None`. Expected:
    `NormalsError::TooFew { month: 1, variable: "temperature_2m_max", .. }`.
  - Vectors of unequal length give `Lengths`.
  - The result passes `WeatherSettings { real: Some(r), ..Default::default() }.validate()`.

- [ ] **Step 2: Run them, expect failure.**

- [ ] **Step 3: Implement** `monthly_normals`: group by `month`, apply the rules in the tests, and use the
  speed-weighted mean of unit vectors for the direction (result in 0..360). Clamp the shares to 0..=1. Days are
  untrusted input: no indexing, compare lengths first.

- [ ] **Step 4: Run them, expect pass.**

- [ ] **Step 5: Commit** — `git commit -m "feat: monthly weather normals from daily series"`

---

### Task 4: Fetching from Open-Meteo

**Files:**
- Create: `crates/naves-export/src/weather_fetch.rs`
- Modify: `crates/naves-export/src/lib.rs` (`pub mod weather_fetch;`)
- Create: `fuzz/fuzz_targets/weather_daily_json.rs`, register it in `fuzz/Cargo.toml` like `osm_overpass_json`,
  seed corpus `fuzz/corpus/weather_daily_json/` (two small hand-written answers: a valid one with nulls, a
  truncated one)
- Modify: `crates/naves-export/tests/fuzz_seeds.rs` (`weather_daily_json_seeds`, same pattern as
  `osm_overpass_json_seeds`)
- Test: `crates/naves-export/tests/weather_fetch.rs`

**Interfaces:**
- Consumes: `naves_core::weather::{DailySeries, monthly_normals, RealWeather, WeatherSettings}`;
  `crate::imagery_fetch::{Http, FetchError}`; the atomic project save that `landcover_fetch` uses.
- Produces:
  ```rust
  pub const OPEN_METEO_ARCHIVE: &str = "https://archive-api.open-meteo.com";
  pub const OPEN_METEO_ARCHIVE_PAID: &str = "https://customer-archive-api.open-meteo.com";
  pub const API_KEY_ENV: &str = "NAVES_OPEN_METEO_API_KEY";
  pub const MAX_ANSWER_BYTES: u64 = 32 << 20;
  pub const SOURCE: &str = "Open-Meteo ERA5-Land / ERA5, 1991-2020";
  /// `{base}/v1/archive?latitude={lat:.4}&longitude={lon:.4}&start_date=1991-01-01&end_date=2020-12-31
  ///  &daily={comma list}&models={model}&timezone=auto&wind_speed_unit=ms[&apikey={key}]`; `base` is used verbatim.
  pub fn archive_url(base: &str, lat: f64, lon: f64, model: &str, daily: &[&str], key: Option<&str>) -> String;
  /// The host a fetch uses: OPEN_METEO_ARCHIVE_PAID with a key, OPEN_METEO_ARCHIVE without.
  pub fn archive_base(key: Option<&str>) -> &'static str;
  pub struct DailyAnswer { pub lat: f64, pub lon: f64, pub elevation: f64,
                           pub dates: Vec<(i32,u8,u8)>, pub columns: BTreeMap<String, Vec<Option<f64>>> }
  pub fn parse_daily(json: &[u8]) -> Result<DailyAnswer, WeatherFetchError>;
  #[derive(thiserror::Error, Debug)] pub enum WeatherFetchError { Fetch(#[from] FetchError), Parse(String),
                           Normals(#[from] NormalsError), Project(#[from] ProjectError) }
  /// `base` is the host (tests pass a fake one; real callers pass `archive_base(key)`). `fetched_year` is the
  /// current year, passed in by the caller so that tests stay deterministic.
  pub fn fetch_weather(project_dir: &Path, base: &str, key: Option<&str>, fetched_year: u16, http: &dyn Http,
                       progress: &dyn Fn(&str)) -> Result<RealWeather, WeatherFetchError>;
  ```
- **Key redaction.** `RealHttp::get` builds `FetchError::Http { url, why }` from the full URL itself (through
  `with_tries` and `http_error`), so the key must be removed after the call.
  - Every error from `http.get` goes through `redact(err, key)`:
    - for `FetchError::Http`, replace the key with `***` in `url` and `why`;
    - for any other variant, return `FetchError::Other(err.to_string().replace(key, "***"))`.
  - `progress` never gets a URL, only the host and the model.
  - A 429 answer fails at once with "Open-Meteo rate limit reached, try again in a minute" (no quick retries).
- **Reading the answer.**
  - Read with `get_bytes` from `imagery_fetch.rs`, made `pub(crate)`. It cuts the body off at `MAX_ANSWER_BYTES`.
  - An error answer `{"error":true,"reason":"…"}` gives `Parse(reason)`, with the key redacted.
  - `lat`, `lon` and `elevation` come from the `era5_land` answer.

- [ ] **Step 1: Write the failing tests** with a fake `Http` that returns canned JSON keyed by URL substring
  (`models=era5_land` / `models=era5`), and records the URLs.
  - `archive_url_fields`: the URL holds:
    - `latitude=`, `longitude=`, `start_date=1991-01-01`, `end_date=2020-12-31`;
    - `timezone=auto`, `wind_speed_unit=ms`, `models=era5_land`;
    - the daily variable list comma-separated.

    `archive_url(OPEN_METEO_ARCHIVE_PAID, …, Some("k"))` starts with
    `https://customer-archive-api.open-meteo.com/v1/archive?` and carries `apikey=k`. Without a key there is no
    `apikey`. `archive_base(Some("k")) == OPEN_METEO_ARCHIVE_PAID` and `archive_base(None) == OPEN_METEO_ARCHIVE`.
  - `parse_daily_error_answer`: `{"error":true,"reason":"Parameter x invalid"}` returns
    `Parse("Parameter x invalid")`.
  - `parse_daily_ok`: a small answer with `latitude`, `longitude`, `elevation`, `daily.time` and two columns,
    one value `null`. Expected: the values and `None` come through and `dates[0] == (1991,1,1)`.
  - `parse_daily_rejects`: missing `daily`, a column longer than `time`, `time` that is not a date, a
    non-number value. All return `Err`, none panic.
  - `fetch_weather_writes_project`: a temp project (copy an existing test fixture) and a fake returning 30
    synthetic years. Expected:
    - two requests (`era5_land` for `temperature_2m_max,temperature_2m_min`; `era5` for
      `precipitation_sum,snowfall_sum,cloud_cover_mean,relative_humidity_2m_mean,wind_speed_10m_max,wind_direction_10m_dominant`);
    - the reloaded `naves.toml` has `weather.real` with `ref_elevation_m` equal to the `era5_land` answer's
      `elevation`, and `source == SOURCE`;
    - existing `min_temp_c`/`max_temp_c` are kept; defaults are used if `[weather]` was absent.
  - `fetch_weather_key_never_saved`: with `key = Some("secret123")`, neither `naves.toml` nor any `progress`
    line contains `secret123`.
  - `fetch_weather_key_redacted_in_errors`: the fake fails with `FetchError::Http { url: <the URL with the key>,
    why: "boom secret123" }`, as `RealHttp` would. The returned error's `to_string()` does not contain
    `secret123`.
  - `fetch_weather_rate_limited`: the fake fails with a 429. The error text says "rate limit".
  - `fetch_weather_size_limit`: the fake is called with `max_bytes == MAX_ANSWER_BYTES`.

- [ ] **Step 2: Run them, expect failure.**
  - Run: `cargo test -p naves-export --test weather_fetch --locked`

- [ ] **Step 3: Implement.**
  - Parse with `serde_json` into untyped `Value`, checking every shape. Cross-check that the columns have the
    length of `time`.
  - `fetch_weather` loads the project, takes `area.center_lat/lon`, makes the two requests, merges them into
    a `DailySeries`, calls `monthly_normals`, sets `project.weather.get_or_insert_with(Default::default).real`,
    and saves with `Project::save(dir)` (atomic).
  - Two requests, one per model. In a probe, `era5_land` returned `null` for precipitation, snowfall, cloud and
    wind, so the split is needed. Whether two 30-year requests stay under the free rate limit is checked in Task 8.
  - Seeds: `fuzz/corpus/weather_daily_json/valid` and `.../truncated`. The seed test expects `Ok` for names
    starting with `valid` and `Err` for the others.

- [ ] **Step 4: Run them, expect pass.** Then run the fuzz target locally for 10 s:
  `cd fuzz && cargo +nightly fuzz run weather_daily_json -- -max_total_time=10`.

- [ ] **Step 5: Commit** — `git commit -m "feat: fetch real monthly weather from Open-Meteo"`
  - The commit body says which crates were considered: none new, `serde_json` and `ureq` are already used.

---

### Task 5: `naves weather fetch`, and the weather in `naves fetch`

`naves fetch` runs `naves_export::fetch_missing::fetch_missing`, which already takes `http: &dyn Http` and is
also used by the GUI (`crates/naves/src/gui/missing_inputs.rs`). The weather step goes in there, after the
loop over the file kinds. The CLI has no endpoint override, and three existing CLI tests (`fetch_skips_kinds_that_are_there`,
`fetch_reports_a_listed_file_that_is_missing`, `a_failed_fetch_keeps_a_listed_file_that_is_gone`) run the real
`naves fetch`. Their fixtures must therefore already hold a `[weather.real]`, or they would go to the network.

**Files:**
- Modify: `crates/naves-export/src/fetch_missing.rs`:
  - `Endpoints` gets `pub weather_base: &'a str` (default `OPEN_METEO_ARCHIVE`) and
    `pub weather_key: Option<&'a str>` (default `None`);
  - `FetchReport` gets `pub weather: Option<Result<f64, String>>`: `None` when the table was already there,
    `Ok(reference height)` after a fetch, `Err(text)` on failure, with the key redacted;
  - "nothing to fetch" also requires `weather.real` to be present;
  - `fetched_year` is a parameter of `fetch_missing` (the binary passes the current year).
- Modify: `crates/naves/src/cli.rs`:
  - a new `Weather { action: WeatherAction }` subcommand with `Fetch { dir: Option<PathBuf> }`, modelled on
    `Landcover` (~lines 144/177/300/955);
  - `fetch_project` (~line 742) sets `weather_base: archive_base(key)` and `weather_key: key`, adds the
    Open-Meteo credit to its opening note, and prints the weather outcome;
  - the key is read once, with `std::env::var(API_KEY_ENV).ok()`, in the binary only;
  - the current year comes from the system clock in the binary (no new crate: derive it from `SystemTime` and
    days since the epoch, or use what the crate already depends on).
- Modify: `crates/naves/src/gui/missing_inputs.rs`: pass the new `Endpoints` fields, then show the weather
  outcome in the same list as the other kinds.
- Test:
  - `crates/naves-export/tests/fetch_missing.rs` (new weather tests; add a valid `[weather.real]` to the
    fixtures of the existing tests, so that they stay offline and unchanged);
  - `crates/naves/tests/cli.rs` (`project_with_every_input` gets a valid `[weather.real]`).
- Docs: `docs/manual/src/cli.md`, `docs/manual/src/getting-started.md` (one sentence where `naves fetch` is
  described), `CHANGELOG.md`

**Interfaces:**
- Consumes: `naves_export::weather_fetch::{fetch_weather, archive_base, OPEN_METEO_ARCHIVE,
  OPEN_METEO_ARCHIVE_PAID, API_KEY_ENV}`.

- [ ] **Step 1: Write the failing tests**
  - In `fetch_missing.rs`, with the fake `Http` the file already uses, extended to answer Open-Meteo URLs with
    30 synthetic years:
    - `fetch_missing_fetches_weather`: a project without `[weather]` ends with `weather.real` set and
      `report.weather == Some(Ok(_))`;
    - `fetch_missing_keeps_weather`: a project with `[weather.real]` makes no Open-Meteo request and gets
      `report.weather == None`;
    - `fetch_missing_weather_failure_reported`: the fake fails. Expected: `Some(Err(text))`, and the other kinds
      are still fetched.
  - In `cli.rs` (`assert_cmd`; `HOME` and `XDG_*` set to temp dirs, as the other CLI tests do):
    - `weather_fetch_help`: `naves weather fetch --help` mentions Open-Meteo, the non-commercial limit and
      `NAVES_OPEN_METEO_API_KEY`;
    - `weather_fetch_bad_dir`: on a directory without a project it exits non-zero and names `naves.toml`;
    - the existing fetch tests still pass unchanged, with their fixtures extended.

- [ ] **Step 2: Run them, expect failure.**
  `cargo test -p naves-export --test fetch_missing --locked` and `cargo test -p naves --test cli --locked`

- [ ] **Step 3: Implement.**
  - Help text: "Fetch real monthly weather (1991–2020) for the area of a project from Open-Meteo into
    `[weather.real]`. The free API is for non-commercial use; set NAVES_OPEN_METEO_API_KEY for a paid key."
  - Result line: `weather: [weather.real] written (reference height <n> m)`.

- [ ] **Step 4: Run them, expect pass.**

- [ ] **Step 5: Docs and commit**
  - `cli.md`: the command, the note and the variable.
  - CHANGELOG: `- naves weather fetch fetches real monthly weather from Open-Meteo; naves fetch and the GUI's missing-inputs fetch get it too.`
  - `git commit -m "feat: naves weather fetch"`

---

### Task 6: The map script

**Files:**
- Modify: `crates/naves-export/src/scripts.rs`
- Create: `crates/naves-export/tests/data/scripts/{temperate,cold,dry}.c` (golden copies of today's output)
- Test: `crates/naves-export/tests/scripts.rs`
- Docs:
  - create `docs/manual/src/weather.md` and add it to `docs/manual/src/SUMMARY.md` after `ground.md`;
  - `CHANGELOG.md`.

  The behaviour change and its manual page go in one commit.

**Interfaces:**
- Consumes: `Project.weather`, `Project.scale.height`, `Project.climate`, and from Task 2: `sun_times`,
  `humidity_baseline`, `weather_chances`, `wind_to_vector`.
- Produces: `mission_script(project: &Project) -> String` (same signature).

**The script.** Today's text stays, unchanged, for `weather: None`. With `[weather]` the class body becomes the
template below.
- `{…}` are generated literals. Floats are printed with `{:.4}`, ints without decimals; arrays are 12
  comma-separated values in month order.
- Parts marked `[real]` appear only when `real` is `Some`.
- Without `real`, `GetBaseEnvTemperatureAtPosition` returns
  `Math.Clamp(super.GetBaseEnvTemperatureAtPosition(pos), NAVES_MIN_TEMP, NAVES_MAX_TEMP)`, and nothing else
  below `GetBaseEnvTemperature` is emitted.
- `{wind_max}` is `{:.4}` of `17.0` for the dry climate (below Nasdara's sandstorm threshold of 18 m/s) and `20.0`
  otherwise.
- `source` is never printed.
- The header comment (above the class) also carries the two attribution lines from the Global Constraints when
  `real` is `Some` (Task 7 tests them).

```c
class {class} : {data}
{
	const float NAVES_MIN_TEMP = {min_temp_c};
	const float NAVES_MAX_TEMP = {max_temp_c};
	// [real] from here
	const float NAVES_REF_ELEVATION = {ref_elevation_m};
	const float NAVES_HEIGHT_SCALE = {scale_height};
	const float NAVES_WIND_MAX = {wind_max};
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
	// [real] to here

	override TStringArray GetDefaultPRAPaths()
	{
		return null;
	}

	// [real] from here
	override void Init()
	{
		super.Init();
		m_Sunrise_Jan = {sunrise_jan};
		m_Sunset_Jan = {sunset_jan};
		m_Sunrise_Jul = {sunrise_jul};
		m_Sunset_Jul = {sunset_jul};
		m_LongestDayOfYear = 172;
		// an admin's cfggameplay.json arrays win, as in vanilla
		if (!CfgGameplayHandler.GetEnvironmentMinTemps() || CfgGameplayHandler.GetEnvironmentMinTemps().Count() != 12)
			m_MinTemps = {t_min_c};
		if (!CfgGameplayHandler.GetEnvironmentMaxTemps() || CfgGameplayHandler.GetEnvironmentMaxTemps().Count() != 12)
			m_MaxTemps = {t_max_c};
		m_TemperaturePerHeightReductionModifier = 0;
		m_NavesHumidity = {humidity_baseline per month};
		m_NavesSnowShare = {snow_share};
		m_NavesWindX = {wind_to_vector x per month};
		m_NavesWindZ = {wind_to_vector z per month};
		m_NavesWindMs = {wind_speed_ms};
		m_NavesClear = {weather_chances clear per month};
		m_NavesBad = {weather_chances bad per month};
		NavesUpdateMonth();
	}

	protected void NavesUpdateMonth()
	{
		int year, month, day, hour, minute;
		g_Game.GetWorld().GetDate(year, month, day, hour, minute);
		m_NavesMonth = Math.Clamp(month, 1, 12);
	}

	override void UpdateBaseEnvTemperature(float timeslice)
	{
		super.UpdateBaseEnvTemperature(timeslice);
		NavesUpdateMonth();
	}

	protected float NavesMoistLapse(float t)
	{
		float es = 6.112 * Math.Pow(Math.EULER, 17.62 * t / (243.12 + t));
		float rs = 0.622 * es / (850.0 - es);
		float tk = t + 273.15;
		return 0.98 * (1.0 + 2501000.0 * rs / (287.0 * tk)) / (1.0 + 2501000.0 * 2501000.0 * rs * 0.622 / (1004.0 * 287.0 * tk * tk));
	}
	// [real] to here

	override float GetBaseEnvTemperature()
	{
		return Math.Clamp(super.GetBaseEnvTemperature(), NAVES_MIN_TEMP, NAVES_MAX_TEMP);
	}

	override float GetBaseEnvTemperatureAtPosition(vector pos)
	{
		float t0 = m_EnvironmentTemperature;
		float hum = Math.Max(m_NavesHumidity[m_NavesMonth - 1], m_Weather.GetOvercast().GetActual());
		float lapse = 0.98 + (NavesMoistLapse(t0) - 0.98) * hum;
		float h = pos[1] / NAVES_HEIGHT_SCALE;
		return Math.Clamp(t0 - lapse * (h - NAVES_REF_ELEVATION) / 100.0, NAVES_MIN_TEMP, NAVES_MAX_TEMP);
	}

	// [real] from here
	override bool WeatherOnBeforeChange(EWeatherPhenomenon type, float actual, float change, float time)
	{
		int m = m_NavesMonth - 1;
		if (!m_NavesPrecipDecided)
			NavesDecidePrecipitation();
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
		float value = Math.Clamp((o - thr) / (1.0 - thr), 0.1, 1.0) * Math.RandomFloatInclusive(0.6, 1.0);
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
	// [real] to here
};
```

Before relying on the template, the implementer checks each vanilla name with the dayzmake MCP tools
(`api_class`/`api_source`). Names to check:
- `Math.WrapFloat`, `Math.RandomFloat01`, `Math.RandomIntInclusive`, `Math.EULER`;
- `Weather.WindDirectionToAngle`, `Vector`, `CfgGameplayHandler.GetEnvironmentMinTemps`;
- the `protected override` on `CalculateWind`, and `m_IsSandstorm`.

If a name differs, use the real one and say so in the commit message. The `modded class MissionBase` part stays
as it is today.

- [ ] **Step 1: Golden copies, committed green first.**
  - Before touching `scripts.rs`, write the three files in `tests/data/scripts/` from today's `mission_script`.
    Use the `project()` helper of `tests/scripts.rs` with each climate and `weather: None`.
  - Add `script_without_weather_unchanged`, which compares against them.
  - Run it: PASS.
  - `git commit -m "test: golden copies of the mission script"`.

- [ ] **Step 2: Write the failing tests** in `crates/naves-export/tests/scripts.rs`:
  - `script_limits_only`: `weather = Some(WeatherSettings::default())`, no `real`. The script contains
    `NAVES_MIN_TEMP = -20.0000`, `NAVES_MAX_TEMP = 38.0000` and `super.GetBaseEnvTemperatureAtPosition(pos)`. It
    does **not** contain `WeatherOnBeforeChange`, `CalculateWind` or `NAVES_REF_ELEVATION`.
  - `script_real_weather_every_climate`: with a full `RealWeather` (`lat` 47.63), for temperate, cold and dry:
    - the class line is `class Naves_<world>_WorldData : EnochData` / `SakhalData` / `NasdaraData`;
    - it contains `override bool WeatherOnBeforeChange`, `protected override void CalculateWind`,
      `super.CalculateWind(`, `if (m_IsSandstorm)`, `NavesApplyPrecipitationLimits();`,
      `GetEnvironmentMaxTemps().Count() != 12`, `m_TemperaturePerHeightReductionModifier = 0;`, and the
      `{:.4}` literal of `t_max_c[6]`;
    - `NAVES_WIND_MAX = 17.0000` for dry and `20.0000` for the others.
  - `script_height_scale`: with `scale.height = 0.5` the script holds `NAVES_HEIGHT_SCALE = 0.5000`.
  - `script_sun_times`: the `{:.4}` literals of `sun_times(47.63)` appear as `m_Sunrise_Jan = …` and so on.
  - `script_source_not_printed`: `source = "XYZZY-SOURCE"` does not appear in the script.
  - `script_deterministic`: the same project gives the same text twice.
  - `script_no_vanilla_copy`: the script contains none of `WEATHER_DATA_LOGGING`, `LIVONIA_ARTY_STRIKE_POS`,
    `m_SameWeatherCnt`.

- [ ] **Step 3: Run them, expect failure.** `cargo test -p naves-export --test scripts --locked`

- [ ] **Step 4: Implement** in `scripts.rs`.
  - Keep today's text as the `None` branch. Build the weather parts as separate functions (`limits_block`,
    `real_init_block`, `weather_machine_block`).
  - Update the module doc: what the script does with and without `[weather]`, and why the temperature is changed
    in `WorldData` rather than per player in `Environment` (the DeerIsle way, which leaves items and fires behind).

- [ ] **Step 5: Run them, expect pass.**

- [ ] **Step 6: Manual page and commit**
  - `weather.md`:
    - what the table is, and how to fetch and edit it;
    - the non-commercial note and the paid key;
    - the limits and why: players feel −20..70 °C; Sakhal's −10 °C nights and Nasdara's 38.4 °C days are the
      game's own references;
    - how height works: real metres; `ref_elevation_m` is the height of the requested point; the lapse depends on
      humidity;
    - that the table drives the weather under every climate, which keeps its look and Nasdara's sandstorm;
    - what the game cannot do: no weather regions, no Foehn yet;
    - an admin's `cfggameplay.json` temperature arrays still win.
  - Run `make docs`.
  - CHANGELOG: `- A map with a [weather] section gets real monthly temperatures, cooling with height by humidity, weather chances, rain or snow, wind and temperature limits.`
  - `git commit -m "feat: the map script applies the weather table"`

---

### Task 7: Open-Meteo credits in the build

**Files:**
- Modify: `crates/naves-export/src/build.rs`: `attribution(...)` (~line 599) gets
  `weather: Option<u16>` (the `fetched_year` of `project.weather.real`); the caller (~line 1462) passes it.
- Modify: `crates/naves-export/src/scripts.rs`: the header comment carries both lines when `real` is `Some`.
- Test: `crates/naves-export/tests/build.rs` (follow the existing `ATTRIBUTION.txt` test), `tests/scripts.rs`
- Docs: `docs/manual/src/credits.md` (an Open-Meteo / ERA5 section with both lines), `CHANGELOG.md`

- [ ] **Step 1: Write the failing tests**
  - `attribution_with_weather`: a build with `real` set (`fetched_year` 2026). `ATTRIBUTION.txt` contains
    `Weather data by Open-Meteo.com` and `Generated using Copernicus Climate Change Service information 2026`.
  - `attribution_without_weather`: neither line appears.
  - `script_attribution_header`: the script with `real` contains both lines.
- [ ] **Step 2: Run them, expect failure.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them, expect pass.** Then run `make docs`.
- [ ] **Step 5: Commit**
  - CHANGELOG: `- Maps with real weather credit Open-Meteo and Copernicus in ATTRIBUTION.txt.`
  - `git commit -m "feat: Open-Meteo credits in the build"`

---

### Task 8: Check in the game (controller only, ask the maintainer first)

Not for a subagent. Before any game run, ask the maintainer.

- [ ] Run `make check` on the branch: it passes.
- [ ] Run `naves weather fetch` on the Berchtesgaden project (a copy under `/var/tmp`). Then:
  - read the table: the July `t_max_c` is in the low twenties, the January `t_min_c` well below 0;
  - run `naves build`.
- [ ] Build a local server tree, on its own ports, as `AGENTS.md` *Testing a built map in the game* describes. Then:
  - the script compiles (server RPT without script errors);
  - with the date set to January, then July, an outdoor thermometer and the player's environment debug show
    the table's values at the reference height. Lower in the valley it is warmer, on the summit colder, by
    about 0.5–1 °C per 100 m of real height;
  - snowfall appears on the `Enoch`-based world in a cold month (the maintainer confirmed 2026-12-12 that snowfall
    works on Livonia, so the effect exists; this checks that our script turns it on). If it doesn't, report it;
  - `GetWind()` points as expected for the month's `wind_dir_deg`. If not, flip the sign in `wind_to_vector`,
    with a test;
  - `RAIN` and `SNOWFALL` events both still arrive while one phenomenon's limits are (0,0) (log them), and a
    rain↔snow flip starts precipitation;
  - two fetches in a row stay under Open-Meteo's free rate limit; record the weight it reports;
  - with `serverTimeAcceleration` high, log the share of time with bad weather over a simulated month and
    compare it with `wet_days`. Tune `weather_chances` to within ±10 points, with a test.
- [ ] Repeat the compile and a short check with `climate = "cold"` and `"dry"`.
- [ ] Write the results to `docs/research/2026-12-12-weather-results.md`. Commit.
