// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fetching the real weather of a project's place from Open-Meteo.
//!
//! `naves weather fetch` writes the `[weather.real]` table of `naves.toml`: the monthly normals of the reference
//! period 1991 to 2020, from the daily values of the `era5_land` and `era5` reanalyses of the archive API. Two
//! requests are needed because `era5_land` has no precipitation, snowfall, cloud cover or wind; the daily series
//! are merged and [`monthly_normals`] adds them up (`naves-core` has the arithmetic, this module the network).
//!
//! The server's answers are untrusted: every answer has a size limit, the shape of the JSON is checked field by
//! field before anything is added up, the API key never reaches a file, a progress line or an error message, and
//! `naves.toml` is only replaced once the whole table is there.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use naves_core::project::{Project, ProjectError};
use naves_core::weather::{
    DailySeries, NormalsError, RealWeather, WeatherSettings, monthly_normals,
};
use serde_json::Value;

use crate::imagery_fetch::{FetchError, Http, get_bytes};

/// Where the archive API of Open-Meteo answers without an API key: free for non-commercial use, with rate limits.
pub const OPEN_METEO_ARCHIVE: &str = "https://archive-api.open-meteo.com";

/// Where the archive API answers with an API key: the customer host, without the free rate limits.
pub const OPEN_METEO_ARCHIVE_PAID: &str = "https://customer-archive-api.open-meteo.com";

/// The environment variable the API key of Open-Meteo comes from, and from nowhere else.
pub const API_KEY_ENV: &str = "NAVES_OPEN_METEO_API_KEY";

/// Largest answer accepted for one request, in bytes: a real answer holds 30 years of daily values, about 0.5 MB.
pub const MAX_ANSWER_BYTES: u64 = 4 << 20;

/// Where the monthly table of a project comes from, as `weather.real.source` records it.
pub const SOURCE: &str = "Open-Meteo ERA5-Land / ERA5, 1991-2020";

/// First day of the reference period.
const START_DATE: &str = "1991-01-01";

/// Last day of the reference period.
const END_DATE: &str = "2020-12-31";

/// The path of the archive query below the host.
const ARCHIVE_PATH: &str = "/v1/archive";

/// The reference period as a progress line names it.
const REFERENCE_YEARS: &str = "1991 to 2020";

/// What the API key is replaced with in every message that leaves this module.
const REDACTED: &str = "***";

/// What a rate-limited fetch says; the free API asks for a minute of patience instead of a quick retry.
const RATE_LIMITED: &str = "Open-Meteo rate limit reached, try again in a minute";

/// How long a rate-limited fetch waits before its one more try: the free API counts its limits per minute.
const RATE_LIMIT_PAUSE: Duration = Duration::from_mins(1);

/// The model whose answer holds the temperatures: one value every day, downscaled to the height of the point.
const LAND_MODEL: &str = "era5_land";

/// The model whose answer holds what [`LAND_MODEL`] leaves empty.
const ERA5_MODEL: &str = "era5";

/// The daily variables asked of [`LAND_MODEL`].
const LAND_DAILY: &[&str] = &["temperature_2m_max", "temperature_2m_min"];

/// The daily variables asked of [`ERA5_MODEL`]: the ones `era5_land` answered with `null` in a probe.
const ERA5_DAILY: &[&str] = &[
    "precipitation_sum",
    "snowfall_sum",
    "cloud_cover_mean",
    "relative_humidity_2m_mean",
    "wind_speed_10m_max",
    "wind_direction_10m_dominant",
];

/// Why a weather fetch failed.
#[derive(Debug, thiserror::Error)]
pub enum WeatherFetchError {
    /// A request failed, or an answer was larger than [`MAX_ANSWER_BYTES`].
    #[error(transparent)]
    Fetch(#[from] FetchError),
    /// The answer is not the JSON of a daily Open-Meteo answer; the message is the server's reason when it gave
    /// one, and otherwise what is wrong with the answer.
    #[error("the weather answer of Open-Meteo cannot be used: {0}")]
    Parse(String),
    /// The daily values do not add up to a monthly table: a month has too few valid days.
    #[error("the daily values of Open-Meteo do not add up to a monthly table: {0}")]
    Normals(#[from] NormalsError),
    /// The project cannot be read, or the table cannot be saved: the message names the field, `weather.real.`
    /// first, which happens when the two models' valid days differ enough to put a monthly minimum above the
    /// maximum of the same month.
    #[error(transparent)]
    Project(#[from] ProjectError),
}

impl WeatherFetchError {
    /// The error with the API key replaced by [`REDACTED`] wherever it could have got in: `RealHttp` builds its
    /// message from the whole URL, and the server may repeat the query in its reason.
    fn redacted(self, key: Option<&str>) -> WeatherFetchError {
        let Some(key) = key.filter(|key| !key.is_empty()) else {
            return self;
        };
        match self {
            WeatherFetchError::Fetch(error) => WeatherFetchError::Fetch(match error {
                FetchError::Http { url, why } => FetchError::Http {
                    url: url.replace(key, REDACTED),
                    why: why.replace(key, REDACTED),
                },
                other => FetchError::Other(other.to_string().replace(key, REDACTED)),
            }),
            WeatherFetchError::Parse(why) => WeatherFetchError::Parse(why.replace(key, REDACTED)),
            other => other,
        }
    }
}

/// The host a fetch uses: [`OPEN_METEO_ARCHIVE_PAID`] with a key, [`OPEN_METEO_ARCHIVE`] without one.
#[must_use]
pub fn archive_base(key: Option<&str>) -> &'static str {
    if key.is_some() {
        OPEN_METEO_ARCHIVE_PAID
    } else {
        OPEN_METEO_ARCHIVE
    }
}

/// The address of the archive query of `model` for the daily `daily` of the reference period at `lat`, `lon`:
/// `{base}/v1/archive?latitude=…&longitude=…&start_date=1991-01-01&end_date=2020-12-31&daily=…&models=…`
/// `&timezone=auto&wind_speed_unit=ms`, and `&apikey=…` when there is a key.
///
/// `base` is used verbatim, so a test can point it at a fake host.
#[must_use]
pub fn archive_url(
    base: &str,
    lat: f64,
    lon: f64,
    model: &str,
    daily: &[&str],
    key: Option<&str>,
) -> String {
    let mut url = format!(
        "{base}{ARCHIVE_PATH}?latitude={lat:.4}&longitude={lon:.4}\
         &start_date={START_DATE}&end_date={END_DATE}&daily={}&models={model}\
         &timezone=auto&wind_speed_unit=ms",
        daily.join(",")
    );
    if let Some(key) = key {
        url.push_str("&apikey=");
        url.push_str(key);
    }
    url
}

/// The daily values of one Open-Meteo answer.
///
/// The columns are parallel to [`DailyAnswer::dates`]: entry `i` of a column is the day `dates[i]` names. A day the
/// model has no value for is `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct DailyAnswer {
    /// Latitude of the grid point the answer is for, in degrees (WGS84).
    pub lat: f64,
    /// Longitude of the grid point the answer is for, in degrees (WGS84).
    pub lon: f64,
    /// Height above sea level of the grid point, in metres: the height the temperatures are downscaled to.
    pub elevation: f64,
    /// One entry per day, as (year, month 1 to 12, day).
    pub dates: Vec<(i32, u8, u8)>,
    /// The daily variables of the answer by the name Open-Meteo gives them, one value per day.
    pub columns: BTreeMap<String, Vec<Option<f64>>>,
}

/// The day a `YYYY-MM-DD` string of an answer names, or `None` if it is not one.
fn date_of(text: &str) -> Option<(i32, u8, u8)> {
    let (year, rest) = text.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    let whole = |part: &str, digits: usize| {
        part.len() == digits && part.bytes().all(|b| b.is_ascii_digit())
    };
    if !whole(year, 4) || !whole(month, 2) || !whole(day, 2) {
        return None;
    }
    let year: i32 = year.parse().ok()?;
    let month: u8 = month.parse().ok()?;
    let day: u8 = day.parse().ok()?;
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((year, month, day))
}

/// Reads one daily answer of Open-Meteo.
///
/// `lat`, `lon` and `elevation` come from the answer's top level, `dates` from `daily.time` and every other member
/// of `daily` is a column. An error answer (`{"error":true,"reason":"…"}`) gives the server's reason.
///
/// # Errors
///
/// [`WeatherFetchError::Parse`] if the answer is not JSON, is an error answer, has no `latitude`, `longitude`,
/// `elevation` or `daily.time`, has a day that is not a `YYYY-MM-DD` date, or has a column that is not a list of
/// numbers with one value per day.
pub fn parse_daily(json: &[u8]) -> Result<DailyAnswer, WeatherFetchError> {
    let answer: Value = serde_json::from_slice(json)
        .map_err(|e| WeatherFetchError::Parse(format!("it is not JSON: {e}")))?;
    if answer.get("error").and_then(Value::as_bool) == Some(true) {
        let reason = answer
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("the server did not say why");
        return Err(WeatherFetchError::Parse(reason.to_string()));
    }
    let number = |field: &str| {
        answer
            .get(field)
            .and_then(Value::as_f64)
            .ok_or_else(|| WeatherFetchError::Parse(format!("the answer has no {field}")))
    };
    let Some(daily) = answer.get("daily").and_then(Value::as_object) else {
        return Err(WeatherFetchError::Parse(
            "the answer has no daily values".to_string(),
        ));
    };
    let Some(times) = daily.get("time").and_then(Value::as_array) else {
        return Err(WeatherFetchError::Parse(
            "the daily values have no time".to_string(),
        ));
    };
    let mut dates = Vec::with_capacity(times.len());
    for time in times {
        let date = time.as_str().and_then(date_of).ok_or_else(|| {
            WeatherFetchError::Parse(format!("{} is not a date", shortened(&time.to_string())))
        })?;
        dates.push(date);
    }
    let mut columns = BTreeMap::new();
    for (name, values) in daily {
        if name == "time" {
            continue;
        }
        let Some(values) = values.as_array() else {
            return Err(WeatherFetchError::Parse(format!(
                "{} is not a list of values",
                shortened(name)
            )));
        };
        if values.len() != dates.len() {
            return Err(WeatherFetchError::Parse(format!(
                "{} has {} values but time has {} days",
                shortened(name),
                values.len(),
                dates.len()
            )));
        }
        let mut column = Vec::with_capacity(values.len());
        for value in values {
            if value.is_null() {
                column.push(None);
                continue;
            }
            let Some(number) = value.as_f64() else {
                return Err(WeatherFetchError::Parse(format!(
                    "{} holds {}, which is not a number",
                    shortened(name),
                    shortened(&value.to_string())
                )));
            };
            column.push(Some(number));
        }
        columns.insert(name.clone(), column);
    }
    Ok(DailyAnswer {
        lat: number("latitude")?,
        lon: number("longitude")?,
        elevation: number("elevation")?,
        dates,
        columns,
    })
}

/// The `name` column of whichever of `answers` holds it, one entry per day of `dates`.
///
/// The answers cover the same days, so they are lined up by the day each value belongs to and not by its position;
/// a variable neither answer holds leaves every day empty, which [`monthly_normals`] then refuses.
fn column(answers: [&DailyAnswer; 2], name: &str, dates: &[(i32, u8, u8)]) -> Vec<Option<f64>> {
    let found = answers.iter().find_map(|answer| {
        Some((
            answer.dates.as_slice(),
            answer.columns.get(name)?.as_slice(),
        ))
    });
    let Some((answer_dates, values)) = found else {
        return vec![None; dates.len()];
    };
    if answer_dates == dates {
        return values.to_vec();
    }
    let by_date: BTreeMap<(i32, u8, u8), Option<f64>> = answer_dates
        .iter()
        .copied()
        .zip(values.iter().copied())
        .collect();
    dates
        .iter()
        .map(|date| by_date.get(date).copied().flatten())
        .collect()
}

/// The daily series of the reference period from the two answers of a fetch.
///
/// The days are the ones [`LAND_MODEL`] answered for, which is the model that holds the temperatures.
fn daily_series(land: &DailyAnswer, era5: &DailyAnswer) -> DailySeries {
    let dates = land.dates.clone();
    let answers = [land, era5];
    DailySeries {
        t_max_c: column(answers, "temperature_2m_max", &dates),
        t_min_c: column(answers, "temperature_2m_min", &dates),
        precip_mm: column(answers, "precipitation_sum", &dates),
        snowfall_cm: column(answers, "snowfall_sum", &dates),
        cloud_cover_pct: column(answers, "cloud_cover_mean", &dates),
        rel_humidity_pct: column(answers, "relative_humidity_2m_mean", &dates),
        wind_speed_max_ms: column(answers, "wind_speed_10m_max", &dates),
        wind_dir_dominant_deg: column(answers, "wind_direction_10m_dominant", &dates),
        dates,
    }
}

/// At most 40 characters of a text taken from an answer, for an error message: the answer is untrusted and may hold
/// a huge string.
fn shortened(text: &str) -> String {
    let mut short: String = text.chars().take(40).collect();
    if text.chars().nth(40).is_some() {
        short.push('…');
    }
    short
}

/// Whether a failed answer is the free API saying that the caller asked too often.
///
/// [`FetchError::Http`] carries the status only as text: `RealHttp` builds it from `ureq`'s own message, which is
/// `http status: 429`, so the number is searched for in it.
fn is_rate_limited(error: &FetchError) -> bool {
    match error {
        FetchError::Http { why, .. } => why.contains("status: 429"),
        _ => false,
    }
}

/// What every request of a fetch needs: the network, the host, the key and the progress lines.
struct Fetcher<'a> {
    /// The network.
    http: &'a dyn Http,
    /// The host, [`archive_base`] for the real callers.
    base: &'a str,
    /// The API key, if there is one.
    key: Option<&'a str>,
    /// Where the short lines about the host, the model and the result go.
    progress: &'a dyn Fn(&str),
}

impl Fetcher<'_> {
    /// Asks for the daily `daily` of `model` at `lat`, `lon`, at most [`MAX_ANSWER_BYTES`] of answer, and reads it.
    /// A rate-limited answer is asked for once more after [`RATE_LIMIT_PAUSE`] and then fails; an answer that is
    /// larger than the limit fails at once.
    fn ask(
        &self,
        lat: f64,
        lon: f64,
        model: &str,
        daily: &[&str],
    ) -> Result<DailyAnswer, WeatherFetchError> {
        let Self {
            http,
            base,
            key,
            progress,
        } = *self;
        let url = archive_url(base, lat, lon, model, daily, key);
        progress(&format!(
            "{base}: asking for the daily values of {model}, {REFERENCE_YEARS}"
        ));
        let bytes = match get_bytes(http, &url, MAX_ANSWER_BYTES) {
            Err(error) if is_rate_limited(&error) => {
                progress(&format!(
                    "{base}: Open-Meteo rate limit reached, trying once more in a minute"
                ));
                http.pause(RATE_LIMIT_PAUSE);
                get_bytes(http, &url, MAX_ANSWER_BYTES)
            }
            first => first,
        }
        .map_err(|error| {
            if is_rate_limited(&error) {
                FetchError::Other(RATE_LIMITED.to_string())
            } else {
                error
            }
        })?;
        let answer = parse_daily(&bytes)?;
        progress(&format!(
            "{base}: {model} answered {} days",
            answer.dates.len()
        ));
        Ok(answer)
    }
}

/// Fetches the real monthly weather of the project's place from Open-Meteo and writes it into `weather.real` of
/// `naves.toml`.
///
/// The place is the centre of the map (`area.center_lat`/`center_lon`); the table is the reference period 1991 to
/// 2020, and its temperatures are downscaled to the height the answer names. `base` is the host, [`archive_base`]
/// for the real callers and a fake in the tests; `key` is the API key, which is never written anywhere: no file,
/// no progress line and no error message holds it. `fetched_year` is the year of the fetch, which the generated
/// script's Copernicus notice carries; the caller passes it so that tests stay deterministic.
///
/// Two requests are made, one per model, and the daily series are merged before [`monthly_normals`] adds them up.
/// `naves.toml` is replaced atomically and only when the whole table is there: a failed fetch leaves it as it was.
/// It is read again before it is replaced, so that a change made during the download stays; if the centre of the map
/// changed, nothing is written and the fetch fails.
/// `progress` gets short lines about the host, the model and the result, never a URL; it is only called from the
/// calling thread.
///
/// # Errors
///
/// [`WeatherFetchError::Fetch`] if the project cannot be read, a request fails, the answer is larger than
/// [`MAX_ANSWER_BYTES`] or Open-Meteo is rate limited, [`WeatherFetchError::Parse`] if an answer cannot be used,
/// [`WeatherFetchError::Normals`] if the days do not add up to a month, and [`WeatherFetchError::Project`] if the
/// table does not validate (a month whose minimum temperature lies above its maximum, say) or cannot be saved.
pub fn fetch_weather(
    project_dir: &Path,
    base: &str,
    key: Option<&str>,
    fetched_year: u16,
    http: &dyn Http,
    progress: &dyn Fn(&str),
) -> Result<RealWeather, WeatherFetchError> {
    fetch(project_dir, base, key, fetched_year, http, progress).map_err(|error| error.redacted(key))
}

/// [`fetch_weather`] without the redaction of the key, which the caller applies to every way out.
fn fetch(
    project_dir: &Path,
    base: &str,
    key: Option<&str>,
    fetched_year: u16,
    http: &dyn Http,
    progress: &dyn Fn(&str),
) -> Result<RealWeather, WeatherFetchError> {
    let area = Project::load(project_dir)?.area;
    let (lat, lon) = (area.center_lat, area.center_lon);
    let fetcher = Fetcher {
        http,
        base,
        key,
        progress,
    };
    let land = fetcher.ask(lat, lon, LAND_MODEL, LAND_DAILY)?;
    let era5 = fetcher.ask(lat, lon, ERA5_MODEL, ERA5_DAILY)?;

    let days = daily_series(&land, &era5);
    let real = monthly_normals(
        &days,
        SOURCE,
        fetched_year,
        land.lat,
        land.lon,
        land.elevation,
    )?;

    // read again: the project may have been changed while the answers were downloaded
    let mut project = Project::load(project_dir)?;
    // the place is all the requests took from the project, and a table that is there is not fetched again
    let moved = |was: f64, is: f64| was.total_cmp(&is).is_ne();
    if moved(lat, project.area.center_lat) || moved(lon, project.area.center_lon) {
        return Err(FetchError::Other(
            "the map was moved while the weather was fetched; nothing was written, fetch it again"
                .to_string(),
        )
        .into());
    }
    project
        .weather
        .get_or_insert_with(WeatherSettings::default)
        .real = Some(real.clone());
    // the save validates the table, and names the field it refuses
    project.save(project_dir)?;
    progress(&format!(
        "wrote the real weather of {:.4}, {:.4} to naves.toml",
        real.lat, real.lon
    ));
    Ok(real)
}
