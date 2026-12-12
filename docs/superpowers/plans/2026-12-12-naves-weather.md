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
  `Generated using Copernicus Climate Change Service information 2026`. The free Open-Meteo API is for
  non-commercial use only; the manual says so.
- The API key comes only from `NAVES_OPEN_METEO_API_KEY`. It is never written to the project, the build, a log
  or an error message.
- Commits: conventional prefixes, one logical change each, `make check` green before a push. End each message with
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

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

1. **A project at a high-latitude place (polar day or night)**, where the sunrise maths has no solution. Expected: sun
   times clamp to 0/24 h, the build still succeeds and the script compiles. Test in Task 2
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
      pub source: String,
      pub lat: f64, pub lon: f64,
      pub ref_elevation_m: f64,
      pub t_max_c: Monthly, pub t_min_c: Monthly,
      pub wet_days: Monthly,      // 0..=1
      pub snow_share: Monthly,    // 0..=1
      pub cloud_cover: Monthly,   // 0..=1
      pub rel_humidity: Monthly,  // 0..=1
      pub wind_dir_deg: Monthly,  // 0..360, direction the wind comes FROM
      pub wind_speed_ms: Monthly, // >= 0
  }
  impl WeatherSettings { pub fn validate(&self) -> Result<(), String>; }
  impl Default for WeatherSettings { /* -20, 38, None */ }
  ```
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
      - a non-finite `ref_elevation_m`.
    - A TOML array of 11 values fails to load: serde's error is enough.
  - In `crates/naves-core/tests/project.rs`:
    - `project_without_weather_roundtrips`: an existing fixture project file loads, has `weather.is_none()`,
      and its saved text contains no `[weather`.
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
  pub fn wind_angle_rad(from_deg: f64) -> f64;
  ```

- [ ] **Step 1: Write the failing tests**
  - `sun_times_equator`: `sun_times(0.0)`. Expected: all sunrises within 0.15 h of 6.0, all sunsets within
    0.15 h of 18.0.
  - `sun_times_berchtesgaden`: `sun_times(47.63)`. Expected: `sunrise_jan` within 0.2 h of 7.9, `sunset_jan` of
    16.1, `sunrise_jul` of 4.0, `sunset_jul` of 20.0, and `longest_day_of_year == 172`.
  - `sun_times_south`: `sun_times(-34.0)`. Expected: `sunrise_jan < sunrise_jul` and
    `longest_day_of_year == 355`.
  - `sun_times_polar_clamps`: `sun_times(80.0)`. Expected: `sunrise_jul == 0.0`, `sunset_jul == 24.0`, and
    `sunrise_jan == sunset_jan` (polar night, the day collapses to noon, 12.0). Nothing NaN.
  - `moist_lapse_values`: `moist_lapse_per_100m(20.0)` in 0.40..0.50, `(0.0)` in 0.55..0.70, `(-20.0)` in
    0.75..0.90. Monotonically rising as the temperature falls.
  - `lapse_bounds`: `lapse_per_100m(t, 0.0)` within 1e-9 of 0.98. `lapse_per_100m(t, 1.0)` equals
    `moist_lapse_per_100m(t)`. For 0 < h < 1 the value lies between them.
  - `humidity_baseline_typical`: `lapse_per_100m(10.0, humidity_baseline(0.75))` is within 0.05 of 0.65 (the
    spec's "typical day").
  - `chances_bounds`: for a grid of `wet_days` and `cloud_cover` in 0..=1 step 0.1, `clear <= bad <= 100`.
    More wet days never lowers `100 - bad`; more cloud never raises `clear`.
  - `wind_angle_known`: `wind_angle_rad(0.0)` (wind from north) and `wind_angle_rad(90.0)` (from east) return the
    angles chosen in Step 3. The results lie in −π..π. The convention is also checked in game (Task 8).

- [ ] **Step 2: Run them, expect failure.**
  - Run: `cargo test -p naves-core --test weather --locked`

- [ ] **Step 3: Implement**
  - `sun_times`:
    - declination ±23.44° (December solstice for "jan", June solstice for "jul");
    - `cos h = (sin(−0.833°) − sin φ sin δ) / (cos φ cos δ)`, clamped to [−1, 1];
    - sunrise = 12 − h/15, sunset = 12 + h/15, in local solar hours;
    - `longest_day_of_year` = 172 for φ ≥ 0, else 355.
  - `moist_lapse_per_100m`: the saturated adiabatic lapse rate at 850 hPa from the standard formula
    `Γd · (1 + Lv·rs/(Rd·T)) / (1 + Lv²·rs·ε/(cp·Rd·T²))`, with rs the saturation mixing ratio from Magnus
    (`Γd = 0.98 °C/100 m`, `Lv = 2.501e6`, `Rd = 287`, `ε = 0.622`, `cp = 1004`).
  - `lapse_per_100m(t, h) = 0.98 + (moist(t) − 0.98) · clamp(h, 0, 1)`.
  - `humidity_baseline`: map relative humidity 0.4..1.0 linearly onto 0..1, clamped. Then tune the slope so
    `humidity_baseline_typical` passes, and document the chosen constants.
  - `weather_chances`:
    - `bad = round(100 − 100·clamp(wet_days · 1.2, 0, 0.9))`;
    - `clear = round(min(bad, 100·(1 − cloud_cover) · 0.8))`;
    - the values are a starting point, to be tuned in Task 8 against the in-game log.
  - `wind_angle_rad`: the game angle for a wind blowing **from** `from_deg` (meteorological, clockwise from north).
    Assume the game's angle is `atan2(x, z)` of the vector the wind blows **to** (x east, z north), so
    `to = from + 180°`; normalise to −π..π.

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
  pub fn monthly_normals(days: &DailySeries, source: &str, lat: f64, lon: f64, ref_elevation_m: f64)
      -> Result<RealWeather, NormalsError>;
  ```

- [ ] **Step 1: Write the failing tests**, on synthetic 30-year series built in the test (seeded, no files):
  - `aggregate_means`: constant `t_max = 10 + month`. Expected: `t_max_c[m] == 10 + m + 1` within 1e-9.
  - `aggregate_wet_days`: every 4th day 5 mm, the rest 0.5 mm. Expected: `wet_days` ≈ 0.25 ± 0.01.
  - `aggregate_snow_share`: precipitation 10 mm with snowfall 3.5 cm. Expected: share 0.5 (3.5 / 0.7 = 5 mm
    of water out of 10).
  - Months without precipitation have `snow_share` 0.
  - `aggregate_wind_direction_circular`: days alternating 350° and 10° at equal speed. Expected: within 1° of
    0°, not 180°. Unequal speeds (350° at 10 m/s, 10° at 2 m/s) pull the result toward 350°.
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
  pub fn archive_url(base: &str, lat: f64, lon: f64, model: &str, daily: &[&str], key: Option<&str>) -> String;
  pub struct DailyAnswer { pub lat: f64, pub lon: f64, pub elevation: f64,
                           pub dates: Vec<(i32,u8,u8)>, pub columns: BTreeMap<String, Vec<Option<f64>>> }
  pub fn parse_daily(json: &[u8]) -> Result<DailyAnswer, WeatherFetchError>;
  #[derive(thiserror::Error, Debug)] pub enum WeatherFetchError { Fetch(#[from] FetchError), Parse(String),
                           Normals(#[from] NormalsError), Project(#[from] ProjectError) }
  pub fn fetch_weather(project_dir: &Path, base: &str, key: Option<&str>, http: &dyn Http,
                       progress: &dyn Fn(&str)) -> Result<RealWeather, WeatherFetchError>;
  ```

- [ ] **Step 1: Write the failing tests** with a fake `Http` that returns canned JSON keyed by URL substring
  (`models=era5_land` / `models=era5`), and records the URLs.
  - `archive_url_fields`: the URL holds:
    - `latitude=`, `longitude=`, `start_date=1991-01-01`, `end_date=2020-12-31`;
    - `timezone=auto`, `wind_speed_unit=ms`, `models=era5_land`;
    - the daily variable list comma-separated.
    With `key = Some("k")` it carries `apikey=k` and starts with `OPEN_METEO_ARCHIVE_PAID`.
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
    line contains `secret123`, and neither does the error text when the fake fails with a URL containing the
    key. To make that hold, `http_error` messages are built from the URL **without** the key.
  - `fetch_weather_size_limit`: the fake is called with `max_bytes == MAX_ANSWER_BYTES`.

- [ ] **Step 2: Run them, expect failure.**
  - Run: `cargo test -p naves-export --test weather_fetch --locked`

- [ ] **Step 3: Implement.**
  - Parse with `serde_json` into untyped `Value`, checking every shape. Cross-check that the columns have the
    length of `time`.
  - `fetch_weather` loads the project, takes `area.center_lat/lon`, makes the two requests, merges them into
    a `DailySeries`, calls `monthly_normals`, sets `project.weather.get_or_insert_with(Default::default).real`,
    and saves atomically.
  - Keep the request count at two; the free API's rate weight allows that comfortably.

- [ ] **Step 4: Run them, expect pass.** Then run the fuzz target locally for 10 s:
  `cd fuzz && cargo +nightly fuzz run weather_daily_json -- -max_total_time=10`.

- [ ] **Step 5: Commit** — `git commit -m "feat: fetch real monthly weather from Open-Meteo"`
  - The commit body says which crates were considered: none new, `serde_json` and `ureq` are already used.

---

### Task 5: `naves weather fetch` and `naves fetch`

**Files:**
- Modify: `crates/naves/src/cli.rs`:
  - a new `Weather { action: WeatherAction }` subcommand with `Fetch { dir: Option<PathBuf> }`, modelled on
    `Landcover` (~line 144/177/300/954);
  - `fetch_project` (~line 742) also fetches the weather when `project.weather` has no `real`, and adds the
    Open-Meteo credit to its opening note.
- Test: `crates/naves/tests/cli.rs`
- Docs: `docs/manual/src/cli.md`, `docs/manual/src/getting-started.md` (one sentence where `naves fetch` is
  described), `CHANGELOG.md`

**Interfaces:**
- Consumes: `naves_export::weather_fetch::{fetch_weather, OPEN_METEO_ARCHIVE, API_KEY_ENV}`.
- The key is read once with `std::env::var(API_KEY_ENV).ok()` in the binary only.

- [ ] **Step 1: Write the failing tests** (`assert_cmd`; `HOME`/`XDG_*` set to temp dirs as the other CLI tests
  do; no network):
  - `weather_fetch_help`: `naves weather fetch --help` mentions Open-Meteo, the non-commercial limit and
    `NAVES_OPEN_METEO_API_KEY`.
  - `weather_fetch_bad_dir`: on a directory without a project it exits non-zero and names `naves.toml`.
  - If the existing CLI tests have an endpoint override for fetches (check how `cli.rs` tests `naves fetch`),
    add `weather_fetch_against_fake_server` the same way. Otherwise the library test in Task 4 covers the
    fetch and this task only tests the wiring above.

- [ ] **Step 2: Run them, expect failure.** `cargo test -p naves --test cli --locked weather`

- [ ] **Step 3: Implement.**
  - Help text: "Fetch real monthly weather (1991–2020) for the area of a project from Open-Meteo into
    `[weather.real]`. The free API is for non-commercial use; set NAVES_OPEN_METEO_API_KEY for a paid key."
  - Print the result line: `weather: [weather.real] written (reference height <n> m)`.

- [ ] **Step 4: Run them, expect pass.**

- [ ] **Step 5: Docs and commit**
  - `cli.md`: the command, the note and the variable.
  - CHANGELOG: `- naves weather fetch fetches real monthly weather from Open-Meteo; naves fetch fetches it too.`
  - `git commit -m "feat: naves weather fetch"`

---

### Task 6: The map script

**Files:**
- Modify: `crates/naves-export/src/scripts.rs`
- Test: `crates/naves-export/tests/scripts.rs`

**Interfaces:**
- Consumes: `Project.weather`, `Project.scale.height`, `Project.climate`, and `sun_times`, `lapse` constants,
  `humidity_baseline`, `weather_chances`, `wind_angle_rad` from Task 2.
- Produces: `mission_script(project: &Project) -> String` (same signature).

What the generated script must contain when `project.weather` is `Some` (class
`Naves_<world>_WorldData : <climate class>`). Every number is a literal printed with `{:.4}`, so the output is
deterministic:

- **Always with `[weather]`:**
  - `const float NAVES_MIN_TEMP`, `NAVES_MAX_TEMP`;
  - `override float GetBaseEnvTemperature()` returns `Math.Clamp(super.GetBaseEnvTemperature(), min, max)`;
  - `override float GetBaseEnvTemperatureAtPosition(vector pos)`:
    - with `real`: the lapse formula below, then the clamp;
    - without `real`: `Math.Clamp(super.GetBaseEnvTemperatureAtPosition(pos), min, max)`.
- **With `real`, in `override void Init()`, after `super.Init()`:**
  - sun times from `sun_times(lat)` and `m_LongestDayOfYear`;
  - `m_MaxTemps`/`m_MinTemps` from the table, each guarded by "only if `CfgGameplayHandler.GetEnvironmentMaxTemps()` is
    null or its `Count() != 12`" (same for Min);
  - `m_TemperaturePerHeightReductionModifier = 0;`
  - the 12-value arrays for `wet_days`-derived chances (`NAVES_CLEAR[12]`, `NAVES_BAD[12]` from `weather_chances`),
    `NAVES_SNOW_SHARE[12]`, `NAVES_HUMIDITY[12]` (`humidity_baseline` of `rel_humidity`),
    `NAVES_WIND_ANGLE[12]` (`wind_angle_rad`), `NAVES_WIND_MS[12]`;
  - `NAVES_REF_ELEVATION`, `NAVES_HEIGHT_SCALE` (`scale.height`).
- **Lapse at run time:**
  - `h = pos[1] / NAVES_HEIGHT_SCALE`;
  - `T0 = m_EnvironmentTemperature`;
  - `hum = Math.Max(NAVES_HUMIDITY[month-1], m_Weather.GetOvercast().GetActual())`;
  - `lapse = 0.98 + (NavesMoistLapse(T0) - 0.98) * hum`;
  - `T = T0 - lapse * (h - NAVES_REF_ELEVATION) / 100`, then clamp.
  - `NavesMoistLapse(float t)` is the same formula as `moist_lapse_per_100m` (Task 2), written out in Enforce
    Script with `Math.Pow`/`Math.Exp` (check the names with the dayzmake `api_class Math` tool).
- **`override bool WeatherOnBeforeChange(EWeatherPhenomenon type, float actual, float change, float time)`:**
  - read the month with `g_Game.GetWorld().GetDate(...)`;
  - for `OVERCAST`: set `m_WeatherDefaultSettings.m_ClearWeatherChance`/`m_BadWeatherChance` from the month, then
    `bool r = super.WeatherOnBeforeChange(...)`, then `NavesApplyPrecipitationLimits()`, and return `r`;
  - for `RAIN` and `SNOWFALL`: do **not** call super. Call `NavesPrecipitation(type)` and return `true`;
  - every other type: `super`, then `NavesApplyPrecipitationLimits()`, and return super's result.
- **`NavesPrecipitationIsSnow()`:**
  - `T = m_EnvironmentTemperature` (reference height);
  - `T < 0` gives snow and `T > 2` gives rain;
  - in between, `Math.RandomFloat01() < NAVES_SNOW_SHARE[month-1]`;
  - the decision is kept in a member and re-drawn only when an `OVERCAST` change happens, so rain and snow do
    not flip every call.
- **`NavesApplyPrecipitationLimits()`:**
  - snow: `GetRain().SetLimits(0,0)`, `GetSnowfall().SetLimits(0,1)`, and
    `SetSnowfallThresholds(m_WeatherDefaultSettings.m_RainThreshold, 1.0, 60)`;
  - rain: `GetSnowfall().SetLimits(0,0)`, `GetRain().SetLimits(0,1)`, and
    `SetRainThresholds(m_WeatherDefaultSettings.m_RainThreshold, 1.0, 60)`.
- **`NavesPrecipitation(type)`:**
  - `o = GetOvercast().GetActual()`;
  - when the phenomenon of `type` is the inactive one, or `o < m_RainThreshold`: set it to `0` with
    `RandomInt(m_RainTimeMin, m_RainTimeMax)` and length `m_RainLengthMin`;
  - otherwise `value = Math.Clamp((o - thr)/(1 - thr), 0.1, 1) * Math.RandomFloat(0.6, 1.0)`, with time and
    length from `m_RainTimeMin/Max` and `m_RainLengthMin/Max`;
  - apply the limits first.
- **`override void CalculateWind(int newWeather, bool suddenChange, out float magnitude, out float direction)`:**
  - month base speed `s = NAVES_WIND_MS[m]`;
  - magnitude: clear `s*RandomFloat(0.4,0.8)`, cloudy `s*RandomFloat(0.6,1.0)`, bad `s*RandomFloat(0.9,1.3)`,
    clamped to 0.5..20;
  - direction `NAVES_WIND_ANGLE[m] + RandomFloat(-0.4, 0.4)`, wrapped to −π..π.

  Do **not** call super.

- [ ] **Step 1: Write the failing tests** in `crates/naves-export/tests/scripts.rs`:
  - `script_without_weather_unchanged`: for each climate, with `weather: None`, the output equals a golden copy
    of today's output (take it from `main` with a test that you commit first, red-free, before changing
    `scripts.rs`).
  - `script_limits_only`: `weather = Some(WeatherSettings::default())` (no `real`). The script contains
    `NAVES_MIN_TEMP = -20.0000`, `NAVES_MAX_TEMP = 38.0000` and `GetBaseEnvTemperatureAtPosition`, and does
    **not** contain `WeatherOnBeforeChange` or `CalculateWind`.
  - `script_real_weather_every_climate`: with a full `RealWeather`, for temperate, cold and dry:
    - the class line is `class Naves_<world>_WorldData : EnochData` / `SakhalData` / `NasdaraData`;
    - it contains `override bool WeatherOnBeforeChange`, `override void CalculateWind`,
      `NavesApplyPrecipitationLimits`, `GetEnvironmentMaxTemps`, `m_TemperaturePerHeightReductionModifier = 0`,
      and the literal of `t_max_c[6]` formatted `{:.4}`.
  - `script_height_scale`: with `scale.height = 0.5`, the script holds `NAVES_HEIGHT_SCALE = 0.5000`.
  - `script_sun_times`: at lat 47.63 the literals of `sun_times(47.63)` appear.
  - `script_deterministic`: the same project gives the same text twice.
  - `script_no_vanilla_copy`: the script contains none of these vanilla-only markers:
    `WEATHER_DATA_LOGGING`, `LIVONIA_ARTY_STRIKE_POS`, `m_SameWeatherCnt`.
  - `#[ignore = "needs DayZ"]` `script_compiles_in_game`: builds the test project into a temp mod. Its body
    may stay a documented stub that calls the existing in-game tooling, if there is one; otherwise the compile
    is checked in Task 8.

- [ ] **Step 2: Run them, expect failure** (except the golden test, committed green first).

- [ ] **Step 3: Implement** in `scripts.rs`.
  - Keep today's text as the `None` branch. Build the weather parts as separate functions (`limits_block`,
    `real_init_block`, `weather_machine_block`) so that each test can name what it checks.
  - Update the module doc: what the script does with and without `[weather]`, and that the DeerIsle-style
    player-only zones were avoided on purpose.

- [ ] **Step 4: Run them, expect pass.** `cargo test -p naves-export --test scripts --locked`

- [ ] **Step 5: Commit**
  - CHANGELOG: `- A map with a [weather] section gets real monthly temperatures, cooling with height by humidity, weather chances, rain or snow, wind and temperature limits.`
  - `git commit -m "feat: the map script applies the weather table"`

---

### Task 7: Attribution and the manual page

**Files:**
- Modify: `crates/naves-export/src/build.rs`: `attribution(...)` (~line 598) gets a `weather: bool`, true when
  `project.weather.real` is `Some`; the caller passes it.
- Modify: `crates/naves-export/src/scripts.rs`: with `real`, the header comment carries both attribution lines.
- Test: `crates/naves-export/tests/build.rs` (the existing ATTRIBUTION test pattern), `scripts.rs`
- Docs:
  - create `docs/manual/src/weather.md` and add it to `SUMMARY.md` after `ground.md`;
  - `docs/manual/src/credits.md`;
  - `CHANGELOG.md`

- [ ] **Step 1: Write the failing tests**
  - `attribution_with_weather`: a build with `real` set. `ATTRIBUTION.txt` contains
    `Weather data by Open-Meteo.com` and `Copernicus Climate Change Service`.
  - `attribution_without_weather`: neither line appears.
  - `script_attribution_header`: the script with `real` contains both lines in its header comment.
- [ ] **Step 2: Run them, expect failure.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them, expect pass.**
- [ ] **Step 5: Docs**
  - `weather.md`:
    - what the table is, and how to fetch and edit it;
    - the non-commercial note and the paid key;
    - the limits and why (heat comfort −20..70 °C; Sakhal and Nasdara as references);
    - how height works (real metres, the humidity-dependent lapse);
    - what the game cannot do (no weather regions, no Foehn yet);
    - the admin's `cfggameplay.json` arrays still win.
  - `credits.md`: an Open-Meteo / ERA5 section with both lines.
  - Run `make docs`.
- [ ] **Step 6: Commit** — `git commit -m "docs: the weather page and the Open-Meteo credits"`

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
  - snowfall appears on the `Enoch`-based world in a cold month. If it doesn't, report it to the maintainer;
  - `GetWind()` points as expected for the month's `wind_dir_deg`. If not, flip the convention in
    `wind_angle_rad`, with a test;
  - with `serverTimeAcceleration` high, log the share of time with bad weather over a simulated month and
    compare it with `wet_days`. Tune `weather_chances` to within ±10 points, with a test.
- [ ] Repeat the compile and a short check with `climate = "cold"` and `"dry"`.
- [ ] Write the results to `docs/research/2026-12-12-weather-results.md`. Commit.
