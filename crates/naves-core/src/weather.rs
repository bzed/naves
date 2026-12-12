// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The weather of a world: the `[weather]` section of the project file.
//!
//! A project without the section has no weather of its own: the map ships the weather of its climate
//! ([`crate::climate`]), which is what the game gives it. The section has two parts: the temperature limits every
//! real weather is scaled to, and the real monthly weather of the project's place, which `naves weather fetch`
//! writes from Open-Meteo ([`RealWeather`]).

use serde::{Deserialize, Serialize};

use crate::project::{ProjectError, invalid};

/// The lowest temperature a map has when the project does not set one, in °C.
pub const DEFAULT_MIN_TEMP_C: f64 = -20.0;

/// The highest temperature a map has when the project does not set one, in °C.
pub const DEFAULT_MAX_TEMP_C: f64 = 38.0;

/// The longest `source` line of a real weather table.
const MAX_SOURCE_CHARS: usize = 500;

/// One value per month, January first.
pub type Monthly = [f64; 12];

/// The `[weather]` section: the temperature limits of the map and, when it was fetched, its real weather.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WeatherSettings {
    /// The lowest temperature of the map in °C, [`DEFAULT_MIN_TEMP_C`] when unset.
    #[serde(default = "default_min")]
    pub min_temp_c: f64,
    /// The highest temperature of the map in °C, [`DEFAULT_MAX_TEMP_C`] when unset.
    #[serde(default = "default_max")]
    pub max_temp_c: f64,
    /// The real weather of the project's place, once `naves weather fetch` has been run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real: Option<RealWeather>,
}

fn default_min() -> f64 {
    DEFAULT_MIN_TEMP_C
}

fn default_max() -> f64 {
    DEFAULT_MAX_TEMP_C
}

impl Default for WeatherSettings {
    fn default() -> Self {
        WeatherSettings {
            min_temp_c: DEFAULT_MIN_TEMP_C,
            max_temp_c: DEFAULT_MAX_TEMP_C,
            real: None,
        }
    }
}

impl WeatherSettings {
    /// Checks the limits and the real weather, if there is one.
    ///
    /// # Errors
    ///
    /// [`ProjectError::Invalid`] with a message that names the field, `weather.` first.
    pub(crate) fn validate(&self) -> Result<(), ProjectError> {
        finite("weather.min_temp_c", self.min_temp_c)?;
        finite("weather.max_temp_c", self.max_temp_c)?;
        if self.min_temp_c >= self.max_temp_c {
            return invalid(format!(
                "weather.max_temp_c ({}) must be above weather.min_temp_c ({})",
                self.max_temp_c, self.min_temp_c
            ));
        }
        if let Some(real) = &self.real {
            real.validate()?;
        }
        Ok(())
    }
}

/// The real monthly weather of the project's place, as Open-Meteo answers for it.
///
/// Every value is per month, January first. The temperatures are the mean daily maximum and minimum of the
/// reference period 1991 to 2020 at [`RealWeather::ref_elevation_m`]; the shares and the probabilities are
/// fractions from 0 to 1. The build scales the temperatures between the project's limits
/// ([`WeatherSettings::min_temp_c`], [`WeatherSettings::max_temp_c`]).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RealWeather {
    /// Where the values come from, for the manual, the attribution and the CLI; never written into the script.
    pub source: String,
    /// The year the data was fetched in, for the Copernicus notice.
    pub fetched_year: u16,
    /// Latitude of the point the data is for, in degrees (WGS84); the script's sun times use it.
    pub lat: f64,
    /// Longitude of the point the data is for, in degrees (WGS84).
    pub lon: f64,
    /// Height above sea level the temperatures are downscaled to, in real metres: the height of the point.
    pub ref_elevation_m: f64,
    /// Mean daily maximum temperature per month, in °C.
    pub t_max_c: Monthly,
    /// Mean daily minimum temperature per month, in °C.
    pub t_min_c: Monthly,
    /// Share of the days of a month with at least 1 mm of precipitation, 0 to 1.
    pub wet_days: Monthly,
    /// Share of the wet days of a month on which it snows, 0 to 1.
    pub snow_share: Monthly,
    /// Mean cloud cover per month, 0 to 1.
    pub cloud_cover: Monthly,
    /// Mean relative humidity per month, 0 to 1.
    pub rel_humidity: Monthly,
    /// Mean wind direction per month in degrees, 0 up to 360: the direction the wind comes from.
    pub wind_dir_deg: Monthly,
    /// Mean wind speed per month, in metres per second.
    pub wind_speed_ms: Monthly,
}

impl RealWeather {
    fn validate(&self) -> Result<(), ProjectError> {
        one_line("weather.real.source", &self.source)?;
        finite("weather.real.ref_elevation_m", self.ref_elevation_m)?;
        if !(-90.0..=90.0).contains(&self.lat) {
            return invalid(format!(
                "weather.real.lat must be in -90..=90, not {}",
                self.lat
            ));
        }
        if !(-180.0..=180.0).contains(&self.lon) {
            return invalid(format!(
                "weather.real.lon must be in -180..=180, not {}",
                self.lon
            ));
        }
        months_where(
            "weather.real.t_max_c",
            &self.t_max_c,
            f64::is_finite,
            "finite",
        )?;
        months_where(
            "weather.real.t_min_c",
            &self.t_min_c,
            f64::is_finite,
            "finite",
        )?;
        for (i, (min, max)) in self.t_min_c.iter().zip(&self.t_max_c).enumerate() {
            if min > max {
                return invalid(format!(
                    "weather.real.t_min_c[{i}] ({min}) is above weather.real.t_max_c[{i}] ({max})"
                ));
            }
        }
        for (field, values) in [
            ("weather.real.wet_days", &self.wet_days),
            ("weather.real.snow_share", &self.snow_share),
            ("weather.real.cloud_cover", &self.cloud_cover),
            ("weather.real.rel_humidity", &self.rel_humidity),
        ] {
            months_where(field, values, |v| (0.0..=1.0).contains(&v), "0 to 1")?;
        }
        months_where(
            "weather.real.wind_dir_deg",
            &self.wind_dir_deg,
            |v| (0.0..360.0).contains(&v),
            "0 up to 360",
        )?;
        months_where(
            "weather.real.wind_speed_ms",
            &self.wind_speed_ms,
            |v| v.is_finite() && v >= 0.0,
            "zero or positive",
        )?;
        Ok(())
    }
}

/// Refuses a value that is not a finite number, naming the field.
fn finite(field: &str, value: f64) -> Result<(), ProjectError> {
    if value.is_finite() {
        return Ok(());
    }
    invalid(format!("{field} must be a finite number, not {value}"))
}

/// Refuses a month table of which one value breaks `rule` (the rest of the message).
fn months_where(
    field: &str,
    values: &Monthly,
    ok: impl Fn(f64) -> bool,
    rule: &str,
) -> Result<(), ProjectError> {
    for (month, value) in values.iter().enumerate() {
        if !ok(*value) {
            return invalid(format!("{field}[{month}] must be {rule}, not {value}"));
        }
    }
    Ok(())
}

/// Refuses text that is empty, has a control character or is longer than [`MAX_SOURCE_CHARS`].
fn one_line(field: &str, text: &str) -> Result<(), ProjectError> {
    if text.trim().is_empty() {
        return invalid(format!("{field} must not be empty"));
    }
    if text.chars().any(char::is_control) {
        return invalid(format!(
            "{field} must be one line without control characters"
        ));
    }
    if text.chars().count() > MAX_SOURCE_CHARS {
        return invalid(format!(
            "{field} is longer than {MAX_SOURCE_CHARS} characters"
        ));
    }
    Ok(())
}
