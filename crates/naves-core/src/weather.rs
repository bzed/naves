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

/// The declination of the sun at a solstice, in degrees: +23.44° in June, −23.44° in December.
const SOLSTICE_DECLINATION_DEG: f64 = 23.44;

/// The elevation of the centre of the sun when it rises and sets, in degrees: refraction and its radius.
const SUNRISE_ELEVATION_DEG: f64 = -0.833;

/// The shortest and the longest half day a map gets, in hours. Vanilla divides by the day length, so a polar
/// day would divide by zero; the half day is clamped instead.
const MIN_HALF_DAY_H: f64 = 0.25;

/// See [`MIN_HALF_DAY_H`]: the longest half day is 23.5 hours, so the sun is up at least half an hour.
const MAX_HALF_DAY_H: f64 = 11.75;

/// The day of the year the `jul` sun times apply to: the 21st of June.
const LONGEST_DAY_OF_YEAR: u16 = 172;

/// The dry adiabatic lapse rate, in °C per 100 m.
const DRY_LAPSE_PER_100M: f64 = 0.98;

/// The pressure the moist adiabatic lapse rate is computed at, in hPa: the 850 hPa level, about 1 500 m up.
const MOIST_LAPSE_PRESSURE_HPA: f64 = 850.0;

/// The latent heat of vaporisation of water, in J/kg.
const LATENT_HEAT_VAPORISATION: f64 = 2_501_000.0;

/// The gas constant of dry air, in J/(kg·K).
const GAS_CONSTANT_DRY_AIR: f64 = 287.0;

/// The specific heat of dry air at constant pressure, in J/(kg·K).
const SPECIFIC_HEAT_AIR: f64 = 1004.0;

/// The ratio of the molar masses of water vapour and dry air, `ε`, 0.622.
const WATER_VAPOUR_RATIO: f64 = 0.622;

/// The offset between °C and K.
const KELVIN_OFFSET: f64 = 273.15;

/// The Magnus formula for the saturation vapour pressure, in hPa: `es = 6.112 · exp(17.62·t / (243.12 + t))`.
const MAGNUS_FACTOR_HPA: f64 = 6.112;

/// See [`MAGNUS_FACTOR_HPA`]: the 17.62 of the exponent.
const MAGNUS_EXPONENT: f64 = 17.62;

/// See [`MAGNUS_FACTOR_HPA`]: the 243.12 °C of the denominator.
const MAGNUS_DENOMINATOR_C: f64 = 243.12;

/// How much a wet day counts towards bad weather: the share is taken 1.2 times over.
const WET_DAY_WEIGHT: f64 = 1.2;

/// The weighted wet share at which a month has the worst weather the chances give.
const WET_SHARE_CAP: f64 = 0.9;

/// How much the cloud cover is weighted against the clear draws.
const CLEAR_CLOUD_FACTOR: f64 = 0.8;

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

/// The sun times of a map, in local solar hours: January and July, and the day the July values apply to.
///
/// The generated script sets the sunrise and the sunset of a month from these, see
/// `WorldData.GetDayTime()`; they are the values of a day at the solstice, so January stands for the winter
/// and July for the summer half of the year.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunTimes {
    /// Sunrise of a January day, in hours after midnight, solar time.
    pub sunrise_jan: f64,
    /// Sunset of a January day, in hours after midnight, solar time.
    pub sunset_jan: f64,
    /// Sunrise of a July day, in hours after midnight, solar time.
    pub sunrise_jul: f64,
    /// Sunset of a July day, in hours after midnight, solar time.
    pub sunset_jul: f64,
    /// The day of the year the July values apply to, 172: the script interpolates the other months between
    /// January and it.
    pub longest_day_of_year: u16,
}

/// The sun times of a place at the latitude `lat_deg`, in degrees (WGS84, north positive).
///
/// The day length comes from the hour angle of the sun at the solstices, with the sun 0.833° below the
/// horizon at sunrise and sunset. Inside the polar circles the half day is clamped to 0.25 to 11.75 hours,
/// so the result is never infinite and never NaN.
///
/// The latitude of the map is positive to the south in the game's world config but negative here, as in
/// any coordinate: `sun_times` takes the geographic latitude, so [`RealWeather::lat`] goes in unchanged.
#[must_use]
pub fn sun_times(lat_deg: f64) -> SunTimes {
    let latitude = lat_deg.to_radians();
    let (sunrise_jan, sunset_jan) = solstice_day(latitude, -SOLSTICE_DECLINATION_DEG);
    let (sunrise_jul, sunset_jul) = solstice_day(latitude, SOLSTICE_DECLINATION_DEG);
    SunTimes {
        sunrise_jan,
        sunset_jan,
        sunrise_jul,
        sunset_jul,
        longest_day_of_year: LONGEST_DAY_OF_YEAR,
    }
}

/// Sunrise and sunset of a day with the given solar declination, in local solar hours.
fn solstice_day(latitude: f64, declination_deg: f64) -> (f64, f64) {
    let declination = declination_deg.to_radians();
    let cos_hour_angle = (SUNRISE_ELEVATION_DEG.to_radians().sin()
        - latitude.sin() * declination.sin())
        / (latitude.cos() * declination.cos());
    let half_day_h = (cos_hour_angle.clamp(-1.0, 1.0).acos().to_degrees() / 15.0)
        .clamp(MIN_HALF_DAY_H, MAX_HALF_DAY_H);
    (12.0 - half_day_h, 12.0 + half_day_h)
}

/// The saturated adiabatic lapse rate at 850 hPa, in °C per 100 m, for air at `temp_c` °C.
///
/// Saturated air cools more slowly than dry air, because the water that condenses on the way up gives its
/// latent heat back. Cold air holds little vapour, so its rate is close to the dry one; warm air is close to
/// 0.4 °C per 100 m. This follows the usual approximation with the dry rate, the latent heat, `ε` and the
/// saturation mixing ratio from the Magnus formula.
#[must_use]
pub fn moist_lapse_per_100m(temp_c: f64) -> f64 {
    let temp_k = temp_c + KELVIN_OFFSET;
    let saturation_hpa =
        MAGNUS_FACTOR_HPA * (MAGNUS_EXPONENT * temp_c / (MAGNUS_DENOMINATOR_C + temp_c)).exp();
    let mixing_ratio =
        WATER_VAPOUR_RATIO * saturation_hpa / (MOIST_LAPSE_PRESSURE_HPA - saturation_hpa);
    DRY_LAPSE_PER_100M
        * (1.0 + LATENT_HEAT_VAPORISATION * mixing_ratio / (GAS_CONSTANT_DRY_AIR * temp_k))
        / (1.0
            + LATENT_HEAT_VAPORISATION.powi(2) * mixing_ratio * WATER_VAPOUR_RATIO
                / (SPECIFIC_HEAT_AIR * GAS_CONSTANT_DRY_AIR * temp_k * temp_k))
}

/// The lapse rate a map cools with, in °C per 100 m, for air at `temp_c` °C and `humidity` from 0 to 1.
///
/// 0 is dry air and cools at 0.98 °C per 100 m, 1 is saturated air and cools at
/// [`moist_lapse_per_100m`]; the script computes the same line at run time from the two rates it carries.
#[must_use]
pub fn lapse_per_100m(temp_c: f64, humidity: f64) -> f64 {
    DRY_LAPSE_PER_100M
        + (moist_lapse_per_100m(temp_c) - DRY_LAPSE_PER_100M) * humidity.clamp(0.0, 1.0)
}

/// How saturated the air of a month counts, from 0 to 1, for a mean relative humidity of `rel_humidity`.
///
/// 40 % and less is dry air and 90 % and more is saturated; the linear part in between gives the spec's
/// typical day (75 %) a lapse of about 0.65 °C per 100 m at 10 °C.
#[must_use]
pub fn humidity_baseline(rel_humidity: f64) -> f64 {
    ((rel_humidity - 0.4) / 0.5).clamp(0.0, 1.0)
}

/// The weather chances of a month, as percentages the script feeds into its weather engine.
///
/// These are the starting values of the generated script, to be tuned in the game against the weather log:
/// Enoch and Sakhal also force about 5 % of the draws to bad weather on top of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chances {
    /// The chance of clear weather, 0 to 100. Never above [`Chances::bad`].
    pub clear: u8,
    /// The chance of bad weather, 0 to 100: it rises with the wet days of the month.
    pub bad: u8,
}

/// The weather chances of a month with `wet_days` from 0 to 1 and a mean `cloud_cover` from 0 to 1.
///
/// Both come out of [`RealWeather`]. More wet days make the weather worse and more cloud leaves fewer clear
/// draws; both are clamped to 0 to 100 and `clear` never exceeds `bad`.
#[must_use]
pub fn weather_chances(wet_days: f64, cloud_cover: f64) -> Chances {
    let bad = percent(100.0 - 100.0 * (wet_days * WET_DAY_WEIGHT).clamp(0.0, WET_SHARE_CAP));
    let clear = percent(
        (100.0 * (1.0 - cloud_cover.clamp(0.0, 1.0)) * CLEAR_CLOUD_FACTOR).min(f64::from(bad)),
    );
    Chances { clear, bad }
}

/// A percentage as a whole number of 0 to 100.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=100"
)]
fn percent(value: f64) -> u8 {
    value.clamp(0.0, 100.0).round() as u8
}

/// The unit vector the wind blows **to**, for a wind that comes from `from_deg` degrees.
///
/// 0° is a wind from the north, 90° from the east, as [`RealWeather::wind_dir_deg`] gives them: the vector is
/// `(−sin, −cos)` of the angle, x pointing east and z pointing north. The script has to turn that into the
/// game's own angle with `Weather.WindDirectionToAngle`, so no angle convention is assumed here.
#[must_use]
pub fn wind_to_vector(from_deg: f64) -> (f64, f64) {
    let from = from_deg.to_radians();
    (-from.sin(), -from.cos())
}
