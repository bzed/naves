// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The `[weather]` section of the project file: the defaults, the real weather table and its limits.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::project::{Project, ProjectError};
use naves_core::weather::{
    DEFAULT_MAX_TEMP_C, DEFAULT_MIN_TEMP_C, Monthly, RealWeather, WeatherSettings,
};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// A project file with the grid of 1024; the tests below add the `[weather]` section.
fn base() -> String {
    let p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    toml::to_string(&p).unwrap()
}

/// The months as numbers, so that the tables below read as a year.
const MONTHS: [f64; 12] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0];

fn months(value: impl Fn(f64) -> f64) -> Monthly {
    MONTHS.map(value)
}

/// A real weather table with every value in range: a mild year around 600 m.
fn real() -> RealWeather {
    RealWeather {
        source: "Open-Meteo ERA5-Land, https://open-meteo.com/".to_string(),
        fetched_year: 2026,
        lat: 47.585,
        lon: 12.965,
        ref_elevation_m: 610.0,
        t_max_c: months(|m| 2.0 + m),
        t_min_c: months(|m| -6.0 + m),
        wet_days: months(|m| 0.3 + 0.02 * m),
        snow_share: months(|m| 0.01 * m),
        cloud_cover: months(|_m| 0.5),
        rel_humidity: months(|_m| 0.75),
        wind_dir_deg: months(|m| 15.0 * m),
        wind_speed_ms: months(|m| 2.5 + 0.1 * m),
    }
}

fn with_real(real: RealWeather) -> Project {
    let mut p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    p.weather = Some(WeatherSettings {
        real: Some(real),
        ..WeatherSettings::default()
    });
    p
}

fn with_limits(min_temp_c: f64, max_temp_c: f64) -> Project {
    let mut p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    p.weather = Some(WeatherSettings {
        min_temp_c,
        max_temp_c,
        real: None,
    });
    p
}

/// The value is out of range: saving refuses it and the message names the field.
fn invalid_field(p: &Project, field: &str) {
    let dir = tempfile::tempdir().unwrap();
    match p.save(dir.path()) {
        Err(ProjectError::Invalid(msg)) => {
            assert!(msg.contains(field), "message {msg:?} does not name {field}");
            assert!(
                msg.starts_with("weather."),
                "message {msg:?} does not start with weather."
            );
        }
        other => panic!("expected Invalid({field}), got {other:?}"),
    }
}

fn invalid_real(change: impl FnOnce(&mut RealWeather), field: &str) {
    let mut r = real();
    change(&mut r);
    invalid_field(&with_real(r), field);
}

/// `[weather]` with nothing in it takes the documented limits and no real weather.
#[test]
fn weather_defaults() {
    let p = Project::parse(&format!("{}\n[weather]\n", base())).unwrap();
    let weather = p.weather.as_ref().unwrap();
    assert!(close(weather.min_temp_c, -20.0), "{}", weather.min_temp_c);
    assert!(close(weather.max_temp_c, 38.0), "{}", weather.max_temp_c);
    assert!(weather.real.is_none());
    // the same values the constants and the default of the section give
    assert!(close(DEFAULT_MIN_TEMP_C, -20.0));
    assert!(close(DEFAULT_MAX_TEMP_C, 38.0));
    let d = WeatherSettings::default();
    assert!(close(d.min_temp_c, DEFAULT_MIN_TEMP_C));
    assert!(close(d.max_temp_c, DEFAULT_MAX_TEMP_C));
    assert!(d.real.is_none());
}

/// A project file of before the weather has no `[weather]` section and no weather.
#[test]
fn a_project_file_without_weather_has_none() {
    assert!(Project::parse(&base()).unwrap().weather.is_none());
}

/// Every value out of range is refused with a message that names the field.
#[test]
fn weather_validation_rejects() {
    // the temperature limits
    invalid_field(&with_limits(10.0, 5.0), "max_temp_c");
    invalid_field(&with_limits(f64::NAN, 38.0), "min_temp_c");
    invalid_field(&with_limits(-20.0, f64::INFINITY), "max_temp_c");

    // the shares and the temperatures of the months
    invalid_real(|r| r.wet_days[3] = 1.5, "wet_days");
    invalid_real(|r| r.t_max_c[0] = f64::NAN, "t_max_c");
    invalid_real(|r| r.t_min_c[11] = f64::NEG_INFINITY, "t_min_c");
    invalid_real(|r| r.t_min_c[6] = r.t_max_c[6] + 1.0, "t_min_c");
    invalid_real(|r| r.snow_share[2] = -0.1, "snow_share");
    invalid_real(|r| r.cloud_cover[5] = 1.2, "cloud_cover");
    invalid_real(|r| r.rel_humidity[0] = -0.1, "rel_humidity");

    // the wind: a direction is 0 up to 360 degrees, a speed is not negative
    invalid_real(|r| r.wind_dir_deg[0] = 360.0, "wind_dir_deg");
    invalid_real(|r| r.wind_dir_deg[1] = -1.0, "wind_dir_deg");
    invalid_real(|r| r.wind_speed_ms[0] = -1.0, "wind_speed_ms");
    invalid_real(|r| r.wind_speed_ms[7] = f64::NAN, "wind_speed_ms");

    // the point the data is for
    invalid_real(|r| r.ref_elevation_m = f64::NAN, "ref_elevation_m");
    invalid_real(|r| r.lat = 91.0, "lat");
    invalid_real(|r| r.lon = -181.0, "lon");

    // the provenance is one short line, as in `[[sources.imagery]]`
    invalid_real(|r| r.source = String::new(), "source");
    invalid_real(|r| r.source = "   ".to_string(), "source");
    invalid_real(|r| r.source = "Open-Meteo\nCC BY 4.0".to_string(), "source");
    invalid_real(|r| r.source = "Open-Meteo\tCC BY 4.0".to_string(), "source");
    invalid_real(|r| r.source = "x".repeat(501), "source");
    let mut long_ok = real();
    long_ok.source = "x".repeat(500);
    let dir = tempfile::tempdir().unwrap();
    assert!(with_real(long_ok).save(dir.path()).is_ok());
}

/// A month table has twelve entries: eleven is a parse error, never a padded or a shifted table.
#[test]
fn a_month_table_needs_twelve_values() {
    for field in [
        "t_max_c",
        "t_min_c",
        "wet_days",
        "snow_share",
        "cloud_cover",
        "rel_humidity",
        "wind_dir_deg",
        "wind_speed_ms",
    ] {
        let eleven: Vec<String> = (0..11u32).map(|i| format!("{:.1}", f64::from(i))).collect();
        let text = format!(
            "{}\n[weather]\n[weather.real]\nsource = \"Open-Meteo\"\nfetched_year = 2026\nlat = 47.5\n\
             lon = 12.9\nref_elevation_m = 600.0\n{field} = [{}]\n",
            base(),
            eleven.join(", ")
        );
        match Project::parse(&text) {
            Err(ProjectError::Parse(e)) => assert!(e.to_string().contains(field), "{field}: {e}"),
            other => panic!("{field}: expected a parse error, got {other:?}"),
        }
    }
}

/// An option the section does not have is refused and named, as anywhere else in the project file.
#[test]
fn an_unknown_weather_option_is_refused() {
    let text = format!("{}\n[weather]\nmin_temp = -20.0\n", base());
    match Project::parse(&text) {
        Err(ProjectError::Parse(e)) => {
            assert!(e.to_string().contains("min_temp"), "{e}");
            assert!(e.to_string().contains("unknown field"), "{e}");
        }
        other => panic!("expected a parse error, got {other:?}"),
    }
}
