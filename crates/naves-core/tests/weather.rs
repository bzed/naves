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
    DEFAULT_MAX_TEMP_C, DEFAULT_MIN_TEMP_C, DailySeries, MIN_VALID_DAYS_PER_MONTH, Monthly,
    NormalsError, RealWeather, SNOW_CM_PER_MM_WATER, WeatherSettings, humidity_baseline,
    lapse_per_100m, moist_lapse_per_100m, monthly_normals, soft_max_temp, sun_times,
    weather_chances, wind_to_vector,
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
    assert!(close(weather.max_temp_c, 30.0), "{}", weather.max_temp_c);
    assert!(weather.real.is_none());
    // the same values the constants and the default of the section give: 30 °C is where a resting player in light
    // clothes starts to overheat, since the heat comfort of the air alone is (T - 24) / 40 and the first warning
    // comes at 0.15
    assert!(close(DEFAULT_MIN_TEMP_C, -20.0));
    assert!(close(DEFAULT_MAX_TEMP_C, 30.0));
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

/// A hot month comes down towards the limit, softly: it keeps its distance from its neighbours instead of being
/// clamped onto the limit with every other hot month.
#[test]
fn a_temperature_above_the_knee_comes_down_softly() {
    // the knee is five degrees under the limit; up to it nothing changes, and the cold side is never touched
    assert!(close(soft_max_temp(-40.0, -20.0, 30.0), -40.0));
    assert!(close(soft_max_temp(0.0, -20.0, 30.0), 0.0));
    assert!(close(soft_max_temp(25.0, -20.0, 30.0), 25.0));
    // a hotter month comes towards the limit without reaching it: Nasdara's mean daily maximum of July is 38.4 °C
    let july = soft_max_temp(38.4, -20.0, 30.0);
    assert!(
        close(july, 25.0 + 5.0 * (1.0 - (-13.4_f64 / 5.0).exp())),
        "{july}"
    );
    assert!(july > 29.0 && july < 30.0, "{july}");
    let june = soft_max_temp(34.0, -20.0, 30.0);
    assert!(june > 25.0 && july > june, "{june} {july}");
    // monotone, and never above the limit
    let mut before = f64::NEG_INFINITY;
    for temp_c in [
        -40.0, -5.0, 0.0, 25.0, 25.1, 26.0, 28.0, 30.0, 32.0, 38.4, 45.0, 60.0,
    ] {
        let capped = soft_max_temp(temp_c, -20.0, 30.0);
        assert!(capped >= before, "{temp_c}");
        assert!(capped <= 30.0, "{temp_c}: {capped}");
        before = capped;
    }
    // a limit of the project's own counts the same way
    assert!(close(
        soft_max_temp(38.4, -20.0, 25.0),
        20.0 + 5.0 * (1.0 - (-18.4_f64 / 5.0).exp())
    ));
    // a value that is not a number stays one, and no limit means no limit
    assert!(soft_max_temp(f64::NAN, -20.0, 30.0).is_nan());
    assert!(close(soft_max_temp(30.0, -20.0, f64::NAN), 30.0));
}

/// In a range narrower than twice the knee the months inside it stay inside it and apart: none falls below the lowest
/// temperature, where the script's clamp would make them equal.
#[test]
fn a_narrow_range_keeps_its_months_apart() {
    let months = [20.5, 21.0, 21.5, 22.0, 30.0].map(|t| soft_max_temp(t, 20.0, 22.0));
    assert!(
        months.iter().all(|&t| (20.0..=22.0).contains(&t)),
        "{months:?}"
    );
    assert!(
        months.windows(2).all(|pair| pair[0] < pair[1]),
        "{months:?}"
    );
    assert!(close(soft_max_temp(25.0, 22.0, 22.0), 22.0));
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
    // the temperatures stay in the range the script's Magnus term and its 850 hPa term hold for
    invalid_real(|r| r.t_min_c[0] = -80.5, "t_min_c");
    invalid_real(|r| r.t_max_c[7] = 60.5, "t_max_c");
    invalid_real(|r| r.snow_share[2] = -0.1, "snow_share");
    invalid_real(|r| r.cloud_cover[5] = 1.2, "cloud_cover");
    invalid_real(|r| r.rel_humidity[0] = -0.1, "rel_humidity");

    // the wind: a direction is 0 up to 360 degrees, a speed is not negative
    invalid_real(|r| r.wind_dir_deg[0] = 360.0, "wind_dir_deg");
    invalid_real(|r| r.wind_dir_deg[1] = -1.0, "wind_dir_deg");
    invalid_real(|r| r.wind_speed_ms[0] = -1.0, "wind_speed_ms");
    invalid_real(|r| r.wind_speed_ms[7] = f64::NAN, "wind_speed_ms");
    invalid_real(|r| r.wind_speed_ms[2] = 100.5, "wind_speed_ms");

    // the point the data is for
    invalid_real(|r| r.ref_elevation_m = f64::NAN, "ref_elevation_m");
    invalid_real(|r| r.lat = 91.0, "lat");
    invalid_real(|r| r.lon = -181.0, "lon");

    // the provenance is one short line, as in `[[sources.imagery]]`
    invalid_real(|r| r.source = String::new(), "source");
    invalid_real(|r| r.source = "   ".to_string(), "source");
    invalid_real(|r| r.source = "Open-Meteo\nCC BY 4.0".to_string(), "source");
    invalid_real(|r| r.source = "Open-Meteo\tCC BY 4.0".to_string(), "source");
    // the source becomes the credit line of the script: it must not be able to end a comment
    invalid_real(
        |r| r.source = "Open-Meteo */ CC BY 4.0".to_string(),
        "source",
    );
    invalid_real(|r| r.source = "x".repeat(501), "source");
    let mut long_ok = real();
    long_ok.source = "x".repeat(500);
    let dir = tempfile::tempdir().unwrap();
    assert!(with_real(long_ok).save(dir.path()).is_ok());
}

/// The edges of the ranges are inside: -80 and 60 °C, a wind of 100 m/s and shares of 0 and 1.
#[test]
fn weather_validation_takes_the_edges() {
    let mut r = real();
    r.t_min_c = months(|_| -80.0);
    r.t_max_c = months(|_| 60.0);
    r.wet_days = months(|m| m / 11.0);
    r.snow_share = months(|_| 0.0);
    r.cloud_cover = months(|_| 1.0);
    r.rel_humidity = months(|_| 0.0);
    r.wind_speed_ms = months(|_| 100.0);
    let dir = tempfile::tempdir().unwrap();
    if let Err(error) = with_real(r).save(dir.path()) {
        panic!("the edges of the ranges are refused: {error}");
    }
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

/// On the equator the sun rises and sets at the same solar hour all year.
#[test]
fn sun_times_equator() {
    let t = sun_times(0.0);
    for (name, value, want) in [
        ("sunrise_jan", t.sunrise_jan, 5.94),
        ("sunset_jan", t.sunset_jan, 18.06),
        ("sunrise_jul", t.sunrise_jul, 5.94),
        ("sunset_jul", t.sunset_jul, 18.06),
    ] {
        assert!(
            (value - want).abs() < 0.15,
            "{name} is {value}, not within 0.15 of {want}"
        );
    }
}

/// Berchtesgaden's sun times, and the day the Jul values apply to.
#[test]
fn sun_times_berchtesgaden() {
    let t = sun_times(47.63);
    for (name, value, want) in [
        ("sunrise_jan", t.sunrise_jan, 7.79),
        ("sunset_jan", t.sunset_jan, 16.21),
        ("sunrise_jul", t.sunrise_jul, 4.01),
        ("sunset_jul", t.sunset_jul, 19.99),
    ] {
        assert!(
            (value - want).abs() < 0.05,
            "{name} is {value}, not within 0.05 of {want}"
        );
    }
    assert_eq!(t.longest_day_of_year, 172);
}

/// South of the equator January is the long day, but the field stays the day the Jul values apply to.
#[test]
fn sun_times_south() {
    let t = sun_times(-34.0);
    assert!(
        t.sunrise_jan < t.sunrise_jul,
        "{} is not before {}",
        t.sunrise_jan,
        t.sunrise_jul
    );
    assert!(
        t.sunset_jan > t.sunset_jul,
        "{} is not after {}",
        t.sunset_jan,
        t.sunset_jul
    );
    assert_eq!(t.longest_day_of_year, 172);
}

/// Inside the polar circles the half day is clamped, never a NaN and never a day longer than 23.5 h.
#[test]
fn sun_times_polar_clamps() {
    let t = sun_times(80.0);
    for (name, value, want) in [
        ("sunrise_jan", t.sunrise_jan, 11.75),
        ("sunset_jan", t.sunset_jan, 12.25),
        ("sunrise_jul", t.sunrise_jul, 0.25),
        ("sunset_jul", t.sunset_jul, 23.75),
    ] {
        assert!(value.is_finite(), "{name} is {value}");
        assert!((value - want).abs() < 1e-9, "{name} is {value}, not {want}");
    }
}

/// The saturated adiabatic lapse rate per 100 m, cold air steeper than warm.
#[test]
fn moist_lapse_values() {
    for (temp_c, low, high) in [
        (20.0, 0.36, 0.44),
        (10.0, 0.45, 0.55),
        (0.0, 0.57, 0.67),
        (-20.0, 0.80, 0.90),
    ] {
        let value = moist_lapse_per_100m(temp_c);
        assert!(
            value > low && value < high,
            "at {temp_c} °C: {value} is not in {low}..{high}"
        );
    }
    let mut last = 0.0;
    for temp_c in [30.0, 20.0, 10.0, 0.0, -10.0, -20.0, -30.0, -40.0] {
        let value = moist_lapse_per_100m(temp_c);
        assert!(value > last, "at {temp_c} °C: {value} is not above {last}");
        last = value;
    }
}

/// Dry air cools dry-adiabatically, saturated air moist-adiabatically, and anything between lies between.
#[test]
fn lapse_bounds() {
    for temp_c in [-30.0, -20.0, 0.0, 10.0, 20.0, 35.0] {
        let dry = lapse_per_100m(temp_c, 0.0);
        assert!(close(dry, 0.98), "at {temp_c} °C: {dry} is not 0.98");
        let moist = moist_lapse_per_100m(temp_c);
        let saturated = lapse_per_100m(temp_c, 1.0);
        assert!(
            close(saturated, moist),
            "at {temp_c} °C: {saturated} is not the moist rate {moist}"
        );
        for humidity in [0.1, 0.25, 0.5, 0.75, 0.9] {
            let value = lapse_per_100m(temp_c, humidity);
            assert!(
                value > moist && value < 0.98,
                "at {temp_c} °C, humidity {humidity}: {value} is not between {moist} and 0.98"
            );
        }
    }
}

/// 75 % relative humidity is the spec's typical day: about 0.65 °C per 100 m at 10 °C.
#[test]
fn humidity_baseline_typical() {
    let value = lapse_per_100m(10.0, humidity_baseline(0.75));
    assert!(
        (value - 0.65).abs() < 0.05,
        "the typical lapse is {value}, not within 0.05 of 0.65"
    );
}

/// The chances stay inside 0 to 100 and move in the direction the weather does.
#[test]
fn chances_bounds() {
    let steps = 0..=10;
    let value = |i: i32| f64::from(i) / 10.0;

    for wet in steps.clone() {
        for cloud in steps.clone() {
            let chances = weather_chances(value(wet), value(cloud));
            assert!(
                chances.clear <= chances.bad,
                "wet {wet}, cloud {cloud}: {} clear is above {} bad",
                chances.clear,
                chances.bad
            );
            assert!(
                chances.bad <= 100,
                "wet {wet}, cloud {cloud}: {} bad is above 100",
                chances.bad
            );
        }
    }

    // more wet days never lowers the share of fair draws
    for cloud in steps.clone() {
        let mut last = 0_u8;
        for wet in steps.clone() {
            let fair = 100 - weather_chances(value(wet), value(cloud)).bad;
            assert!(
                fair >= last,
                "cloud {cloud}: {fair} fair draws at {wet} wet days, down from {last}"
            );
            last = fair;
        }
    }

    // more cloud never raises the share of clear draws
    for wet in steps.clone() {
        let mut last = 100_u8;
        for cloud in steps.clone() {
            let clear = weather_chances(value(wet), value(cloud)).clear;
            assert!(
                clear <= last,
                "wet {wet}: {clear} clear draws at {cloud} cloud, up from {last}"
            );
            last = clear;
        }
    }
}

/// The wind vector points where the wind blows to, east as x and north as z.
#[test]
fn wind_vector_known() {
    let (x, z) = wind_to_vector(0.0);
    assert!(
        close(x, 0.0) && close(z, -1.0),
        "wind from the north blows to ({x}, {z})"
    );
    let (x, z) = wind_to_vector(90.0);
    assert!(
        close(x, -1.0) && close(z, 0.0),
        "wind from the east blows to ({x}, {z})"
    );
}

/// The days of the reference period, 1991-01-01 to 2020-12-31, one entry per day.
fn reference_dates() -> Vec<(i32, u8, u8)> {
    fn leap(year: i32) -> bool {
        (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
    }
    let mut dates = Vec::new();
    for year in 1991..=2020 {
        for month in 1..=12_u8 {
            let last = match month {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                _ if leap(year) => 29,
                _ => 28,
            };
            for day in 1..=last {
                dates.push((year, month, day));
            }
        }
    }
    dates
}

/// A reference-period series with mild values that are constant per month, so that the mean of a month is
/// that constant whichever of its days are missing.
fn series() -> DailySeries {
    let dates = reference_dates();
    let mut s = DailySeries {
        dates,
        ..DailySeries::default()
    };
    let calendar = s.dates.clone();
    fill(&mut s.t_max_c, &calendar, |month, _| {
        Some(10.0 + f64::from(month))
    });
    fill(&mut s.t_min_c, &calendar, |month, _| {
        Some(-5.0 + f64::from(month))
    });
    fill(&mut s.precip_mm, &calendar, |_, _| Some(0.5));
    fill(&mut s.snowfall_cm, &calendar, |_, _| Some(0.0));
    fill(&mut s.cloud_cover_pct, &calendar, |_, _| Some(50.0));
    fill(&mut s.rel_humidity_pct, &calendar, |_, _| Some(75.0));
    fill(&mut s.wind_speed_max_ms, &calendar, |_, _| Some(5.0));
    fill(&mut s.wind_dir_dominant_deg, &calendar, |_, _| Some(180.0));
    s
}

/// Replaces a column of the series from `value(month, day)`.
fn fill(
    column: &mut Vec<Option<f64>>,
    dates: &[(i32, u8, u8)],
    value: impl Fn(u8, usize) -> Option<f64>,
) {
    *column = dates
        .iter()
        .enumerate()
        .map(|(day, (_, month, _))| value(*month, day))
        .collect();
}

/// The normals of `days` for Berchtesgaden, as `naves weather fetch` asks for them.
fn normals(days: &DailySeries) -> Result<RealWeather, NormalsError> {
    monthly_normals(
        days,
        "Open-Meteo ERA5-Land / ERA5, 1991-2020",
        2026,
        47.585,
        12.965,
        610.0,
    )
}

fn normals_ok(days: &DailySeries) -> RealWeather {
    match normals(days) {
        Ok(real) => real,
        Err(e) => panic!("expected the normals, got {e}"),
    }
}

/// The distance between two directions in degrees, 0 to 180.
fn circular_gap(a: f64, b: f64) -> f64 {
    let gap = (a - b).rem_euclid(360.0);
    gap.min(360.0 - gap)
}

/// A month's mean is the mean of its valid days, and the table is January first.
#[test]
fn aggregate_means() {
    let real = normals_ok(&series());
    for (index, value) in real.t_max_c.iter().enumerate() {
        let want = 10.0 + MONTHS[index] + 1.0;
        assert!(
            close(*value, want),
            "t_max_c[{index}] is {value}, not {want}"
        );
    }
    for (index, value) in real.t_min_c.iter().enumerate() {
        let want = -5.0 + MONTHS[index] + 1.0;
        assert!(
            close(*value, want),
            "t_min_c[{index}] is {value}, not {want}"
        );
    }
    for (name, values, want) in [
        ("cloud_cover", &real.cloud_cover, 0.5),
        ("rel_humidity", &real.rel_humidity, 0.75),
        ("wind_speed_ms", &real.wind_speed_ms, 5.0),
    ] {
        for (index, value) in values.iter().enumerate() {
            assert!(
                close(*value, want),
                "{name}[{index}] is {value}, not {want}"
            );
        }
    }
    // the provenance and the point are copied unchanged
    assert_eq!(real.fetched_year, 2026);
    assert_eq!(real.source, "Open-Meteo ERA5-Land / ERA5, 1991-2020");
    assert!(close(real.lat, 47.585) && close(real.lon, 12.965));
    assert!(close(real.ref_elevation_m, 610.0));
}

/// A wet day has at least 1 mm of precipitation: every fourth day 5 mm, the rest 0.5 mm, is a share of 0.25.
#[test]
fn aggregate_wet_days() {
    let mut s = series();
    let calendar = s.dates.clone();
    fill(&mut s.precip_mm, &calendar, |_, day| {
        Some(if day % 4 == 0 { 5.0 } else { 0.5 })
    });
    let real = normals_ok(&s);
    for (index, value) in real.wet_days.iter().enumerate() {
        assert!(
            (value - 0.25).abs() < 0.01,
            "wet_days[{index}] is {value}, not within 0.01 of 0.25"
        );
    }
    // 1 mm itself is a wet day, 0.99 mm is not
    let mut s = series();
    let calendar = s.dates.clone();
    fill(&mut s.precip_mm, &calendar, |_, day| {
        Some(if day % 2 == 0 { 1.0 } else { 0.99 })
    });
    let real = normals_ok(&s);
    for (index, value) in real.wet_days.iter().enumerate() {
        assert!(
            (value - 0.5).abs() < 0.01,
            "wet_days[{index}] is {value}, not within 0.01 of 0.5"
        );
    }
}

/// The share of the precipitation that fell as snow is its water equivalent: 3.5 cm is 5 mm of water.
#[test]
fn aggregate_snow_share() {
    assert!(close(SNOW_CM_PER_MM_WATER, 0.7));
    let mut s = series();
    let calendar = s.dates.clone();
    fill(&mut s.precip_mm, &calendar, |_, _| Some(10.0));
    fill(&mut s.snowfall_cm, &calendar, |_, _| Some(3.5));
    let real = normals_ok(&s);
    for (index, value) in real.snow_share.iter().enumerate() {
        assert!(
            close(*value, 0.5),
            "snow_share[{index}] is {value}, not 0.5"
        );
    }
}

/// A month without precipitation has no share: there is nothing the snow could be a share of.
#[test]
fn aggregate_snow_share_of_a_dry_month() {
    let mut s = series();
    let calendar = s.dates.clone();
    fill(&mut s.precip_mm, &calendar, |month, _| {
        Some(if month == 2 { 0.0 } else { 10.0 })
    });
    fill(&mut s.snowfall_cm, &calendar, |_, _| Some(3.5));
    let real = normals_ok(&s);
    assert!(
        close(real.snow_share[1], 0.0),
        "February's snow share is {}, not 0",
        real.snow_share[1]
    );
    assert!(
        close(real.snow_share[0], 0.5),
        "January's snow share is {}, not 0.5",
        real.snow_share[0]
    );
}

/// 350° and 10° average to north, not to south: the mean is taken on the circle.
#[test]
fn aggregate_wind_direction_circular() {
    let mut s = series();
    let calendar = s.dates.clone();
    fill(&mut s.wind_dir_dominant_deg, &calendar, |_, day| {
        Some(if day % 2 == 0 { 350.0 } else { 10.0 })
    });
    fill(&mut s.wind_speed_max_ms, &calendar, |_, _| Some(5.0));
    let real = normals_ok(&s);
    for (index, value) in real.wind_dir_deg.iter().enumerate() {
        assert!(
            circular_gap(*value, 0.0) < 1.0,
            "wind_dir_deg[{index}] is {value}, not within 1° of 0°"
        );
    }

    // a day with a stronger wind pulls the mean its way
    fill(&mut s.wind_speed_max_ms, &calendar, |_, day| {
        Some(if day % 2 == 0 { 10.0 } else { 2.0 })
    });
    let real = normals_ok(&s);
    for (index, value) in real.wind_dir_deg.iter().enumerate() {
        let to_fast = circular_gap(*value, 350.0);
        let to_slow = circular_gap(*value, 10.0);
        assert!(
            to_fast < to_slow,
            "wind_dir_deg[{index}] is {value}: {to_fast}° from 350°, {to_slow}° from 10°"
        );
    }
}

/// A mean of directions opposite to north is never 360°: the table holds 0 up to 360.
#[test]
fn aggregate_wind_direction_never_360() {
    let mut s = series();
    let calendar = s.dates.clone();
    fill(&mut s.wind_dir_dominant_deg, &calendar, |_, _| {
        // a tiny negative angle: `rem_euclid` alone would give exactly 360.0
        Some(-1e-15)
    });
    fill(&mut s.wind_speed_max_ms, &calendar, |_, _| Some(5.0));
    let real = normals_ok(&s);
    for (index, value) in real.wind_dir_deg.iter().enumerate() {
        assert!(
            (0.0..360.0).contains(value),
            "wind_dir_deg[{index}] is {value}, not in 0 up to 360"
        );
        assert!(
            circular_gap(*value, 0.0) < 1e-6,
            "wind_dir_deg[{index}] is {value}, not north"
        );
    }
}

/// Percentages become shares from 0 to 1.
#[test]
fn aggregate_percent_to_share() {
    let mut s = series();
    let calendar = s.dates.clone();
    fill(&mut s.cloud_cover_pct, &calendar, |_, _| Some(60.0));
    fill(&mut s.rel_humidity_pct, &calendar, |_, _| Some(80.0));
    let real = normals_ok(&s);
    for (index, value) in real.cloud_cover.iter().enumerate() {
        assert!(
            close(*value, 0.6),
            "cloud_cover[{index}] is {value}, not 0.6"
        );
    }
    for (index, value) in real.rel_humidity.iter().enumerate() {
        assert!(
            close(*value, 0.8),
            "rel_humidity[{index}] is {value}, not 0.8"
        );
    }
}

/// Days without a value are skipped: they change neither a mean nor a share.
#[test]
fn aggregate_skips_nulls() {
    let whole = normals_ok(&series());

    let mut s = series();
    for column in [
        &mut s.t_max_c,
        &mut s.t_min_c,
        &mut s.precip_mm,
        &mut s.snowfall_cm,
        &mut s.cloud_cover_pct,
        &mut s.rel_humidity_pct,
        &mut s.wind_speed_max_ms,
        &mut s.wind_dir_dominant_deg,
    ] {
        for (day, value) in column.iter_mut().enumerate() {
            if day % 10 == 0 {
                *value = None;
            }
        }
    }
    let nulled = normals_ok(&s);

    for (name, whole, nulled) in [
        ("t_max_c", &whole.t_max_c, &nulled.t_max_c),
        ("t_min_c", &whole.t_min_c, &nulled.t_min_c),
        ("wet_days", &whole.wet_days, &nulled.wet_days),
        ("snow_share", &whole.snow_share, &nulled.snow_share),
        ("cloud_cover", &whole.cloud_cover, &nulled.cloud_cover),
        ("rel_humidity", &whole.rel_humidity, &nulled.rel_humidity),
        ("wind_dir_deg", &whole.wind_dir_deg, &nulled.wind_dir_deg),
        ("wind_speed_ms", &whole.wind_speed_ms, &nulled.wind_speed_ms),
    ] {
        for (index, (a, b)) in whole.iter().zip(nulled).enumerate() {
            assert!(
                close(*a, *b),
                "{name}[{index}]: {a} without nulls, {b} with them"
            );
        }
    }
}

/// A month with almost no values is refused, and the error names the month and the variable.
#[test]
fn aggregate_too_few_days_errors() {
    let mut s = series();
    let calendar = s.dates.clone();
    fill(&mut s.t_max_c, &calendar, |month, _| {
        if month == 1 {
            None
        } else {
            Some(10.0 + f64::from(month))
        }
    });
    match normals(&s) {
        Err(NormalsError::TooFew {
            month,
            variable,
            valid,
            needed,
        }) => {
            assert_eq!(month, 1);
            assert_eq!(variable, "temperature_2m_max");
            assert_eq!(valid, 0);
            assert_eq!(needed, MIN_VALID_DAYS_PER_MONTH);
        }
        other => panic!("expected TooFew for January, got {other:?}"),
    }
}

/// Columns of different lengths are not one entry per day, and are refused before anything is added up.
#[test]
fn aggregate_lengths_error() {
    let mut s = series();
    assert!(s.wind_dir_dominant_deg.pop().is_some());
    assert!(matches!(normals(&s), Err(NormalsError::Lengths)));

    let mut s = series();
    assert!(s.dates.pop().is_some());
    assert!(matches!(normals(&s), Err(NormalsError::Lengths)));
}

/// The table the aggregation produces passes the validation of the project file.
#[test]
fn aggregate_result_validates() {
    let real = normals_ok(&series());
    let text = format!(
        "{}\n[weather]\n[weather.real]\n{}",
        base(),
        toml::to_string(&real).unwrap()
    );
    let project = match Project::parse(&text) {
        Ok(p) => p,
        Err(e) => panic!("the normals are not a valid [weather.real]: {e}"),
    };
    let weather = project.weather.unwrap();
    let parsed = weather.real.unwrap();
    for (index, value) in parsed.t_max_c.iter().enumerate() {
        let want = 10.0 + MONTHS[index] + 1.0;
        assert!(
            close(*value, want),
            "t_max_c[{index}] is {value}, not {want}"
        );
    }
    assert_eq!(parsed.fetched_year, real.fetched_year);
}
