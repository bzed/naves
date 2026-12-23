// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves weather fetch`: the Open-Meteo request, its answer and the table a fetch writes into a project.
//! No test touches the network: the answers come from a fake `Http`.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use naves_core::project::Project;
use naves_core::weather::{DEFAULT_MAX_TEMP_C, DEFAULT_MIN_TEMP_C, RealWeather, WeatherSettings};
use naves_export::imagery_fetch::{FetchError, Http};
use naves_export::weather_fetch::{
    MAX_ANSWER_BYTES, OPEN_METEO_ARCHIVE, OPEN_METEO_ARCHIVE_PAID, SOURCE, WeatherFetchError,
    archive_base, archive_url, fetch_weather, parse_daily,
};

/// One request the fake saw: the URL and the size limit it was given.
type Seen = (String, u64);

/// What a fake answers for one URL.
type Handler = Box<dyn Fn(&str) -> Result<Vec<u8>, FetchError> + Send + Sync>;

/// The network of the tests: canned answers, and a record of what was asked for.
struct Fake {
    handler: Handler,
    seen: Mutex<Vec<Seen>>,
    pauses: Mutex<Vec<Duration>>,
}

impl Fake {
    fn new(handler: impl Fn(&str) -> Result<Vec<u8>, FetchError> + Send + Sync + 'static) -> Fake {
        Fake {
            handler: Box::new(handler),
            seen: Mutex::new(Vec::new()),
            pauses: Mutex::new(Vec::new()),
        }
    }

    /// The pauses asked for, in order; the fake records them instead of waiting.
    fn pauses(&self) -> Vec<Duration> {
        self.pauses.lock().unwrap().clone()
    }

    fn requests(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn urls(&self) -> Vec<String> {
        self.requests().into_iter().map(|(url, _)| url).collect()
    }
}

impl Http for Fake {
    fn get(&self, url: &str, max_bytes: u64, out: &mut dyn Write) -> Result<(), FetchError> {
        self.seen.lock().unwrap().push((url.to_string(), max_bytes));
        let bytes = (self.handler)(url)?;
        out.write_all(&bytes).map_err(|e| FetchError::Http {
            url: url.to_string(),
            why: e.to_string(),
        })
    }

    fn post_json(&self, _: &str, _: &str, _: u64) -> Result<Vec<u8>, FetchError> {
        Err(FetchError::Other(
            "the weather is asked for with GET".to_string(),
        ))
    }

    fn pause(&self, how_long: Duration) {
        self.pauses.lock().unwrap().push(how_long);
    }
}

/// The days of the reference period, as (year, month, day).
fn reference_days() -> Vec<(i32, u8, u8)> {
    let mut days = Vec::new();
    for year in 1991..=2020 {
        for month in 1..=12 {
            for day in 1..=days_in_month(year, month) {
                days.push((year, month, day));
            }
        }
    }
    days
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

/// An answer of Open-Meteo for the whole reference period, one value per day of the month.
fn answer(lat: f64, lon: f64, elevation: f64, columns: &[(&str, &dyn Fn(u8) -> f64)]) -> Vec<u8> {
    let days = reference_days();
    let time: Vec<String> = days
        .iter()
        .map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
        .collect();
    let mut daily = serde_json::Map::new();
    daily.insert("time".to_string(), serde_json::json!(time));
    for (name, value) in columns {
        let values: Vec<f64> = days.iter().map(|(_, month, _)| value(*month)).collect();
        daily.insert((*name).to_string(), serde_json::json!(values));
    }
    serde_json::to_vec(&serde_json::json!({
        "latitude": lat,
        "longitude": lon,
        "elevation": elevation,
        "timezone": "GMT",
        "daily_units": {"time": "iso8601"},
        "daily": daily,
    }))
    .unwrap()
}

/// The answer of `era5` for a fetch: precipitation, snowfall, cloud cover, humidity and wind.
fn open_meteo_era5_answer() -> Vec<u8> {
    answer(
        47.5718,
        12.9465,
        480.0,
        &[
            // every day of an even month is wet, none of an odd one
            ("precipitation_sum", &|month: u8| {
                if month.is_multiple_of(2) { 5.0 } else { 0.0 }
            }),
            ("snowfall_sum", &|_: u8| 0.0),
            ("cloud_cover_mean", &|_: u8| 50.0),
            ("relative_humidity_2m_mean", &|_: u8| 70.0),
            ("wind_speed_10m_max", &|_: u8| 5.0),
            ("wind_direction_10m_dominant", &|_: u8| 180.0),
        ],
    )
}

/// The answer of `era5_land` for a fetch: the temperatures, downscaled to a height of its own.
fn open_meteo_land_answer() -> Vec<u8> {
    // a different height than the `era5` answer, to see which one the table takes
    answer(
        47.5718,
        12.9465,
        523.0,
        &[
            ("temperature_2m_max", &|month: u8| 8.0 + f64::from(month)),
            ("temperature_2m_min", &|month: u8| f64::from(month) - 2.0),
        ],
    )
}

/// The two answers a fetch asks for: the temperatures of `era5_land`, everything else of `era5`.
fn open_meteo() -> Fake {
    Fake::new(|url| {
        if url.contains("models=era5_land") {
            Ok(open_meteo_land_answer())
        } else if url.contains("models=era5") {
            Ok(open_meteo_era5_answer())
        } else {
            Err(FetchError::Other(format!(
                "not an Open-Meteo request: {url}"
            )))
        }
    })
}

/// The example project of the spike, as `examples/berchtesgaden/naves.toml` holds it.
fn example_project(dir: &Path) -> Project {
    let toml = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/berchtesgaden/naves.toml"),
    )
    .unwrap();
    std::fs::write(dir.join("naves.toml"), toml).unwrap();
    Project::load(dir).unwrap()
}

#[test]
fn archive_url_fields() {
    let url = archive_url(
        OPEN_METEO_ARCHIVE,
        47.5718,
        12.9465,
        "era5_land",
        &["temperature_2m_max", "temperature_2m_min"],
        None,
    );
    assert!(
        url.starts_with("https://archive-api.open-meteo.com/v1/archive?"),
        "{url}"
    );
    for part in [
        "latitude=47.5718",
        "longitude=12.9465",
        "start_date=1991-01-01",
        "end_date=2020-12-31",
        "timezone=auto",
        "wind_speed_unit=ms",
        "models=era5_land",
        "daily=temperature_2m_max,temperature_2m_min",
    ] {
        assert!(url.contains(part), "{part} is missing from {url}");
    }
    assert!(!url.contains("apikey"), "no key, so no apikey: {url}");

    let paid = archive_url(
        OPEN_METEO_ARCHIVE_PAID,
        47.5718,
        12.9465,
        "era5",
        &["precipitation_sum"],
        Some("k"),
    );
    assert!(
        paid.starts_with("https://customer-archive-api.open-meteo.com/v1/archive?"),
        "{paid}"
    );
    assert!(paid.contains("apikey=k"), "{paid}");

    assert_eq!(archive_base(Some("k")), OPEN_METEO_ARCHIVE_PAID);
    assert_eq!(archive_base(None), OPEN_METEO_ARCHIVE);
}

#[test]
fn parse_daily_error_answer() {
    let error = parse_daily(br#"{"error":true,"reason":"Parameter x invalid"}"#).unwrap_err();
    assert!(matches!(&error, WeatherFetchError::Parse(_)), "{error}");
    assert!(
        error.to_string().contains("Parameter x invalid"),
        "the reason of the server: {error}"
    );
}

#[test]
fn parse_daily_ok() {
    let json = br#"{
        "latitude": 47.5,
        "longitude": 12.9,
        "elevation": 523.0,
        "daily_units": {"time": "iso8601", "temperature_2m_max": "\u00b0C"},
        "daily": {
            "time": ["1991-01-01", "1991-01-02"],
            "temperature_2m_max": [1.5, null],
            "temperature_2m_min": [-2.5, -3.0]
        }
    }"#;
    let answer = parse_daily(json).unwrap();
    assert!((answer.lat - 47.5).abs() < 1e-9);
    assert!((answer.lon - 12.9).abs() < 1e-9);
    assert!((answer.elevation - 523.0).abs() < 1e-9);
    assert_eq!(answer.dates.first().copied(), Some((1991, 1, 1)));
    assert_eq!(answer.dates.len(), 2);
    let maxima = answer
        .columns
        .get("temperature_2m_max")
        .expect("the column");
    assert_eq!(maxima.first().copied().flatten(), Some(1.5));
    assert_eq!(maxima.get(1).copied().flatten(), None, "the null day");
    let minima = answer
        .columns
        .get("temperature_2m_min")
        .expect("the column");
    assert_eq!(minima.first().copied().flatten(), Some(-2.5));
    assert_eq!(
        answer.columns.get("time"),
        None,
        "the days are not a column"
    );
}

#[test]
fn parse_daily_rejects() {
    // no daily values at all
    let error =
        parse_daily(br#"{"latitude": 1.0, "longitude": 2.0, "elevation": 3.0}"#).unwrap_err();
    assert!(matches!(&error, WeatherFetchError::Parse(_)), "{error}");
    // a column with more values than there are days
    let error = parse_daily(
        br#"{"latitude": 1.0, "longitude": 2.0, "elevation": 3.0,
             "daily": {"time": ["1991-01-01"], "temperature_2m_max": [1.0, 2.0]}}"#,
    )
    .unwrap_err();
    assert!(matches!(&error, WeatherFetchError::Parse(_)), "{error}");
    // a day that is not a date
    let error = parse_daily(
        br#"{"latitude": 1.0, "longitude": 2.0, "elevation": 3.0,
             "daily": {"time": ["01.01.1991"], "temperature_2m_max": [1.0]}}"#,
    )
    .unwrap_err();
    assert!(matches!(&error, WeatherFetchError::Parse(_)), "{error}");
    // a value that is not a number
    let error = parse_daily(
        br#"{"latitude": 1.0, "longitude": 2.0, "elevation": 3.0,
             "daily": {"time": ["1991-01-01"], "temperature_2m_max": ["warm"]}}"#,
    )
    .unwrap_err();
    assert!(matches!(&error, WeatherFetchError::Parse(_)), "{error}");
    // not JSON at all
    let error = parse_daily(b"{\"daily\":").unwrap_err();
    assert!(matches!(&error, WeatherFetchError::Parse(_)), "{error}");
}

#[test]
fn fetch_weather_writes_project() {
    let dir = tempfile::tempdir().unwrap();
    let before = example_project(dir.path());
    assert!(before.weather.is_none(), "the example has no [weather]");
    let fake = open_meteo();
    let lines = Mutex::new(Vec::new());
    let real = fetch_weather(
        dir.path(),
        "https://weather.example",
        None,
        2026,
        &fake,
        &|line| lines.lock().unwrap().push(line.to_string()),
    )
    .unwrap();

    // two requests, one per model, each for its own variables
    let urls = fake.urls();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(urls[0].contains("models=era5_land"), "{}", urls[0]);
    assert!(
        urls[0].contains("daily=temperature_2m_max,temperature_2m_min"),
        "{}",
        urls[0]
    );
    assert!(urls[1].contains("models=era5&"), "{}", urls[1]);
    assert!(
        urls[1].contains(
            "daily=precipitation_sum,snowfall_sum,cloud_cover_mean,relative_humidity_2m_mean,\
             wind_speed_10m_max,wind_direction_10m_dominant"
        ),
        "{}",
        urls[1]
    );

    // the table comes from both answers, and the height and the point from the `era5_land` one
    assert!(
        (real.ref_elevation_m - 523.0).abs() < 1e-9,
        "{}",
        real.ref_elevation_m
    );
    assert!((real.lat - 47.5718).abs() < 1e-9);
    assert!((real.lon - 12.9465).abs() < 1e-9);
    assert_eq!(real.source, SOURCE);
    assert_eq!(real.fetched_year, 2026);
    assert!((real.t_max_c[0] - 9.0).abs() < 1e-9, "January: 8 + 1");
    assert!((real.t_min_c[0] - -1.0).abs() < 1e-9, "January: 1 - 2");
    assert!((real.wet_days[0] - 0.0).abs() < 1e-9, "odd months are dry");
    assert!((real.wet_days[1] - 1.0).abs() < 1e-9, "even months are wet");
    assert!((real.cloud_cover[0] - 0.5).abs() < 1e-9);
    assert!((real.rel_humidity[0] - 0.7).abs() < 1e-9);
    assert!((real.wind_dir_deg[0] - 180.0).abs() < 1e-9);
    assert!((real.wind_speed_ms[0] - 5.0).abs() < 1e-9);

    // `naves.toml` has it, and the limits are the defaults it did not have
    let after = Project::load(dir.path()).unwrap();
    let weather = after.weather.expect("the [weather] section");
    let stored = weather.real.expect("the real weather in naves.toml");
    assert_eq!(stored.source, real.source);
    assert_eq!(stored.fetched_year, real.fetched_year);
    assert!((stored.ref_elevation_m - real.ref_elevation_m).abs() < 1e-9);
    assert!((stored.lat - real.lat).abs() < 1e-9);
    assert!((stored.lon - real.lon).abs() < 1e-9);
    for (stored, returned) in [
        (&stored.t_max_c, &real.t_max_c),
        (&stored.t_min_c, &real.t_min_c),
        (&stored.wet_days, &real.wet_days),
        (&stored.snow_share, &real.snow_share),
        (&stored.cloud_cover, &real.cloud_cover),
        (&stored.rel_humidity, &real.rel_humidity),
        (&stored.wind_dir_deg, &real.wind_dir_deg),
        (&stored.wind_speed_ms, &real.wind_speed_ms),
    ] {
        for (month, (stored, returned)) in stored.iter().zip(returned).enumerate() {
            assert!(
                (stored - returned).abs() < 1e-9,
                "month {month}: {stored}, not {returned}"
            );
        }
    }
    assert!((weather.min_temp_c - DEFAULT_MIN_TEMP_C).abs() < 1e-9);
    assert!((weather.max_temp_c - DEFAULT_MAX_TEMP_C).abs() < 1e-9);
    assert!(!lines.into_inner().unwrap().is_empty(), "progress lines");
}

#[test]
fn fetch_weather_keeps_the_limits() {
    let dir = tempfile::tempdir().unwrap();
    let toml = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/berchtesgaden/naves.toml"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("naves.toml"),
        format!("{toml}\n[weather]\nmin_temp_c = -5.0\nmax_temp_c = 30.0\n"),
    )
    .unwrap();
    Project::load(dir.path()).unwrap();
    let fake = open_meteo();
    fetch_weather(
        dir.path(),
        "https://weather.example",
        None,
        2026,
        &fake,
        &|_| {},
    )
    .unwrap();
    let weather: WeatherSettings = Project::load(dir.path())
        .unwrap()
        .weather
        .expect("the [weather] section");
    assert!((weather.min_temp_c - -5.0).abs() < 1e-9);
    assert!((weather.max_temp_c - 30.0).abs() < 1e-9);
    assert!(weather.real.is_some());
}

#[test]
fn fetch_weather_reports_an_inverted_month() {
    let dir = tempfile::tempdir().unwrap();
    example_project(dir.path());
    // the two models' valid days differ, so a month's mean minimum can end up above its mean maximum
    let fake = Fake::new(|url| {
        if url.contains("models=era5_land") {
            Ok(answer(
                47.5718,
                12.9465,
                523.0,
                &[
                    ("temperature_2m_max", &|month: u8| f64::from(month)),
                    ("temperature_2m_min", &|month: u8| 20.0 + f64::from(month)),
                ],
            ))
        } else {
            Ok(open_meteo_era5_answer())
        }
    });
    let error = fetch_weather(
        dir.path(),
        "https://weather.example",
        None,
        2026,
        &fake,
        &|_| {},
    )
    .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("weather.real.t_min_c[0]"), "{text}");
    assert!(
        Project::load(dir.path()).unwrap().weather.is_none(),
        "a table that does not validate is not written"
    );
}

#[test]
fn fetch_weather_key_never_saved() {
    let dir = tempfile::tempdir().unwrap();
    example_project(dir.path());
    let fake = open_meteo();
    let lines = Mutex::new(Vec::new());
    fetch_weather(
        dir.path(),
        "https://weather.example",
        Some("secret123"),
        2026,
        &fake,
        &|line| lines.lock().unwrap().push(line.to_string()),
    )
    .unwrap();
    let toml = std::fs::read_to_string(dir.path().join("naves.toml")).unwrap();
    assert!(!toml.contains("secret123"), "the key is in naves.toml");
    let lines = lines.into_inner().unwrap();
    assert!(!lines.is_empty(), "progress lines");
    for line in &lines {
        assert!(!line.contains("secret123"), "{line}");
    }
    // it did go out, with the paid host
    let urls = fake.urls();
    assert!(urls[0].contains("apikey=secret123"), "{}", urls[0]);
    assert!(
        urls[0].starts_with("https://weather.example/"),
        "{}",
        urls[0]
    );
}

#[test]
fn fetch_weather_key_redacted_in_errors() {
    let dir = tempfile::tempdir().unwrap();
    example_project(dir.path());
    // what `RealHttp` gives: the whole URL, key and all
    let fake = Fake::new(|url| {
        Err(FetchError::Http {
            url: url.to_string(),
            why: "boom secret123".to_string(),
        })
    });
    let error = fetch_weather(
        dir.path(),
        "https://weather.example",
        Some("secret123"),
        2026,
        &fake,
        &|_| {},
    )
    .unwrap_err();
    let text = error.to_string();
    assert!(!text.contains("secret123"), "{text}");
    assert!(text.contains("***"), "{text}");
}

#[test]
fn fetch_weather_rate_limited() {
    let dir = tempfile::tempdir().unwrap();
    example_project(dir.path());
    // `ureq` writes the status into the message: `http status: 429`
    let fake = Fake::new(|url| {
        Err(FetchError::Http {
            url: url.to_string(),
            why: "http status: 429".to_string(),
        })
    });
    let error = fetch_weather(
        dir.path(),
        "https://weather.example",
        None,
        2026,
        &fake,
        &|_| {},
    )
    .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("rate limit"), "{text}");
    // one wait of a minute and one more try, no more
    assert_eq!(fake.pauses(), vec![Duration::from_mins(1)]);
    assert_eq!(fake.requests().len(), 2);
    // nothing was written
    assert!(
        Project::load(dir.path()).unwrap().weather.is_none(),
        "a failed fetch leaves naves.toml as it was"
    );
}

#[test]
fn fetch_weather_waits_a_minute_and_tries_once_more() {
    let dir = tempfile::tempdir().unwrap();
    example_project(dir.path());
    // the free API refuses the second request of a fetch once, then answers
    let refused = std::sync::atomic::AtomicBool::new(false);
    let fake = Fake::new(move |url| {
        if url.contains("models=era5_land") {
            Ok(open_meteo_land_answer())
        } else if !refused.swap(true, std::sync::atomic::Ordering::SeqCst) {
            Err(FetchError::Http {
                url: url.to_string(),
                why: "http status: 429".to_string(),
            })
        } else {
            Ok(open_meteo_era5_answer())
        }
    });
    let lines = Mutex::new(Vec::new());
    fetch_weather(
        dir.path(),
        "https://weather.example",
        None,
        2026,
        &fake,
        &|line| lines.lock().unwrap().push(line.to_string()),
    )
    .unwrap();
    assert_eq!(fake.pauses(), vec![Duration::from_mins(1)]);
    assert_eq!(fake.requests().len(), 3);
    let lines = lines.into_inner().unwrap();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("rate limit") && line.contains("minute")),
        "{lines:?}"
    );
    assert!(Project::load(dir.path()).unwrap().weather.is_some());
}

#[test]
fn fetch_weather_size_limit() {
    let dir = tempfile::tempdir().unwrap();
    example_project(dir.path());
    let fake = open_meteo();
    fetch_weather(
        dir.path(),
        "https://weather.example",
        None,
        2026,
        &fake,
        &|_| {},
    )
    .unwrap();
    for (url, limit) in fake.requests() {
        assert_eq!(limit, MAX_ANSWER_BYTES, "{url}");
    }
}

/// A fetch during which `change` is applied to the project on disk, after the first answer.
fn fetch_while_changing(
    dir: &Path,
    change: impl Fn(&mut Project),
) -> Result<RealWeather, WeatherFetchError> {
    let fake = open_meteo();
    fetch_weather(dir, OPEN_METEO_ARCHIVE, None, 2026, &fake, &|line| {
        if line.contains("era5_land answered") {
            let mut edited = Project::load(dir).unwrap();
            change(&mut edited);
            edited.save(dir).unwrap();
        }
    })
}

#[test]
fn a_setting_changed_during_the_download_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    example_project(dir.path());
    // the editor saves at once, while the fetch is between its two requests
    let real = fetch_while_changing(dir.path(), |p| p.name = "Renamed".to_string()).unwrap();
    let saved = Project::load(dir.path()).unwrap();
    assert_eq!(saved.name, "Renamed");
    assert_eq!(saved.weather.unwrap().real, Some(real));
}

#[test]
fn a_map_moved_during_the_download_gets_no_weather_of_the_old_place() {
    for (lat, lon) in [(0.5, 0.0), (0.0, 0.5)] {
        let dir = tempfile::tempdir().unwrap();
        example_project(dir.path());
        let error = fetch_while_changing(dir.path(), |p| {
            p.area.center_lat += lat;
            p.area.center_lon += lon;
        })
        .unwrap_err();
        assert!(error.to_string().contains("moved"), "{error}");
        let saved = Project::load(dir.path()).unwrap();
        assert!(saved.weather.and_then(|w| w.real).is_none());
    }
}
