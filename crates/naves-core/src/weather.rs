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

/// The highest temperature a map has when the project does not set one, in °C: 30, where a resting player in light
/// clothes starts to overheat. The game's scripts give the heat comfort of the air alone as `(T - 24) / 40` and the
/// first heat warning at 0.15, which is `T = 30`.
pub const DEFAULT_MAX_TEMP_C: f64 = 30.0;

/// How far below the map's highest temperature ([`WeatherSettings::max_temp_c`]) the months of a real weather table
/// keep the values they have; above it they come down towards the limit, see [`soft_max_temp`].
const SOFT_LIMIT_KNEE_C: f64 = 5.0;

/// The longest `source` line of a real weather table.
const MAX_SOURCE_CHARS: usize = 500;

/// The lowest temperature a real weather table may hold, in °C: below it the saturation vapour pressure and the
/// 850 hPa term of the script are not meaningful.
const MIN_TEMP_C: f64 = -80.0;

/// The highest temperature a real weather table may hold, in °C, see [`MIN_TEMP_C`].
const MAX_TEMP_C: f64 = 60.0;

/// The strongest mean wind speed a real weather table may hold, in m/s: the game's own wind never comes close.
const MAX_WIND_SPEED_MS: f64 = 100.0;

/// One value per month, January first.
pub type Monthly = [f64; 12];

/// The declination of the sun at a solstice, in degrees: +23.44° in June, −23.44° in December.
const SOLSTICE_DECLINATION_DEG: f64 = 23.44;

/// The elevation of the centre of the sun when it rises and sets, in degrees: refraction and its radius.
const SUNRISE_ELEVATION_DEG: f64 = -0.833;

/// The shortest and the longest half day a map gets, in hours. Vanilla divides by the day length, so a polar
/// day would divide by zero; the half day is clamped instead.
const MIN_HALF_DAY_H: f64 = 0.25;

/// See [`MIN_HALF_DAY_H`]: the longest half day is 11.75 hours, so the sun is up for at most 23.5 hours of a
/// polar day, and down for at least half an hour.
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
/// fractions from 0 to 1. The script keeps the temperature of a month, with its height term, inside the project's
/// limits ([`WeatherSettings::min_temp_c`], [`WeatherSettings::max_temp_c`]): a hot month comes down towards the
/// limit with [`soft_max_temp`], so that the warmest month stays the warmest, and a cold one is clamped.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RealWeather {
    /// Where the values come from: one line without control characters, which the credits of the finished map
    /// show. The script's comment carries it unless it is the source of `naves weather fetch`, whose
    /// two notices then stand in its place.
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
    /// Share of a month's precipitation that falls as snow (water equivalent), 0 to 1.
    pub snow_share: Monthly,
    /// Mean cloud cover per month, 0 to 1.
    pub cloud_cover: Monthly,
    /// Mean relative humidity per month, 0 to 1.
    pub rel_humidity: Monthly,
    /// Mean wind direction per month in degrees, 0 up to 360: the direction the wind comes from.
    pub wind_dir_deg: Monthly,
    /// Mean of the daily maximum wind speed of a month, in metres per second.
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
        // The range the game's lapse rate and the script's terms hold for; an admin's cfggameplay.json temperatures
        // bypass the project file and are clamped by the script instead.
        months_where(
            "weather.real.t_max_c",
            &self.t_max_c,
            |v| (MIN_TEMP_C..=MAX_TEMP_C).contains(&v),
            "in -80..=60",
        )?;
        months_where(
            "weather.real.t_min_c",
            &self.t_min_c,
            |v| (MIN_TEMP_C..=MAX_TEMP_C).contains(&v),
            "in -80..=60",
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
            |v| (0.0..=MAX_WIND_SPEED_MS).contains(&v),
            "0 to 100",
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

/// Refuses text that is empty, has a control character, holds the end of a block comment or is longer than
/// [`MAX_SOURCE_CHARS`]: the source becomes the credit line of the script, which must not end its comment.
fn one_line(field: &str, text: &str) -> Result<(), ProjectError> {
    if text.trim().is_empty() {
        return invalid(format!("{field} must not be empty"));
    }
    if text.chars().any(char::is_control) {
        return invalid(format!(
            "{field} must be one line without control characters"
        ));
    }
    if text.contains("*/") {
        return invalid(format!("{field} must not hold `*/`"));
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
/// `lat_deg` is the geographic latitude, north positive: the latitude the table was fetched for, so
/// [`RealWeather::lat`] goes in unchanged. Only the game's world config carries the other sign, positive to the
/// south (`naves build` writes `latitude = -lat` there); that line is not what these times are read from.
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

/// `temp_c` brought down softly to `max_temp_c`, in °C, on a map whose lowest temperature is `min_temp_c`.
///
/// Up to a knee of five degrees under the limit (half of the range between the two limits where that is less, so that
/// no value inside a narrow range is pushed below it) the value is unchanged; above it the value is
/// `knee + 5 · (1 - exp(-(t - knee) / 5))` (with that half instead of 5), which rises with `t` and stays below the limit without reaching it. A
/// limit that clamped instead would put every hot month on the limit, and a desert's July would be as warm as its
/// June. The cold side is not touched, and a value that is not a number stays one.
#[must_use]
pub fn soft_max_temp(temp_c: f64, min_temp_c: f64, max_temp_c: f64) -> f64 {
    if !max_temp_c.is_finite() || temp_c.is_nan() {
        return temp_c;
    }
    let depth = SOFT_LIMIT_KNEE_C.min((max_temp_c - min_temp_c) / 2.0);
    let knee = max_temp_c - depth;
    if temp_c <= knee {
        return temp_c;
    }
    if depth <= 0.0 {
        return max_temp_c;
    }
    knee + depth * (1.0 - (-(temp_c - knee) / depth).exp())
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

/// The daily values of the reference period 1991 to 2020, one entry per day.
///
/// The columns are parallel: entry `i` of every column is the day [`DailySeries::dates`] names. The aggregation
/// skips a day whose value is missing, so the columns may come from answers of different models.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DailySeries {
    /// One entry per day, as (year, month 1 to 12, day).
    pub dates: Vec<(i32, u8, u8)>,
    /// The day's maximum temperature, in °C.
    pub t_max_c: Vec<Option<f64>>,
    /// The day's minimum temperature, in °C.
    pub t_min_c: Vec<Option<f64>>,
    /// The day's precipitation sum, in millimetres.
    pub precip_mm: Vec<Option<f64>>,
    /// The day's snowfall sum, in centimetres.
    pub snowfall_cm: Vec<Option<f64>>,
    /// The day's mean cloud cover, in per cent.
    pub cloud_cover_pct: Vec<Option<f64>>,
    /// The day's mean relative humidity, in per cent.
    pub rel_humidity_pct: Vec<Option<f64>>,
    /// The day's maximum wind speed at 10 m, in metres per second.
    pub wind_speed_max_ms: Vec<Option<f64>>,
    /// The day's dominant wind direction in degrees from north: the direction the wind comes from.
    pub wind_dir_dominant_deg: Vec<Option<f64>>,
}

/// The least valid days a month needs before its normals mean anything.
///
/// The reference period is 30 years, about 900 days per month, so this leaves room for the days an answer
/// leaves out without letting a month rest on a handful of them.
pub const MIN_VALID_DAYS_PER_MONTH: usize = 300;

/// The water equivalent of a centimetre of snowfall, in millimetres of precipitation.
///
/// Open-Meteo gives the snowfall depth of a day, so [`monthly_normals`] divides by this to compare it with the
/// precipitation of the same day.
pub const SNOW_CM_PER_MM_WATER: f64 = 0.7;

/// The precipitation from which on a day counts as wet, in millimetres.
const WET_DAY_MM: f64 = 1.0;

/// The months of a year, the length of [`Monthly`].
const MONTHS_PER_YEAR: usize = 12;

/// Why the daily values of the reference period do not add up to a monthly table.
#[derive(Debug, thiserror::Error)]
pub enum NormalsError {
    /// A month has fewer valid days than [`MIN_VALID_DAYS_PER_MONTH`], so its mean would mean nothing.
    #[error("{variable}: only {valid} valid days in month {month} (need {needed})")]
    TooFew {
        /// The month, 1 to 12.
        month: u8,
        /// The name Open-Meteo gives the variable, `temperature_2m_max` and so on.
        variable: &'static str,
        /// How many days of that month had a value.
        valid: usize,
        /// How many days it takes, [`MIN_VALID_DAYS_PER_MONTH`].
        needed: usize,
    },
    /// The columns are not one entry per day: they cannot be lined up, so nothing is added up.
    #[error("the daily series have different lengths")]
    Lengths,
}

/// The monthly normals of `days`, which must span the reference period 1991 to 2020.
///
/// The days are grouped by their calendar month and each month gets, as [`RealWeather`] holds them:
/// - the mean of the maximum and of the minimum temperature, of the cloud cover, of the relative humidity and of
///   the maximum wind speed;
/// - `wet_days`: the share of the days with at least 1 mm of precipitation;
/// - `snow_share`: the water equivalent of the snowfall over the precipitation of the days that have both;
/// - `wind_dir_deg`: the circular mean of the daily directions, each weighted by its speed, in degrees from
///   north, 0 up to 360.
///
/// The percentages become shares from 0 to 1 and the shares are clamped to that range.
///
/// `source`, `fetched_year`, `lat`, `lon` and `ref_elevation_m` are copied into the result: they are the
/// provenance of the answer and the point it is for, which the aggregation does not change.
///
/// # Errors
///
/// [`NormalsError::Lengths`] if the columns of `days` are not one entry per day, and [`NormalsError::TooFew`] if
/// a month of one variable has fewer than [`MIN_VALID_DAYS_PER_MONTH`] valid days.
pub fn monthly_normals(
    days: &DailySeries,
    source: &str,
    fetched_year: u16,
    lat: f64,
    lon: f64,
    ref_elevation_m: f64,
) -> Result<RealWeather, NormalsError> {
    one_entry_per_day(days)?;

    // The month of every entry as the index of its accumulator; a month outside 1 to 12 counts as missing.
    let months: Vec<Option<usize>> = days
        .dates
        .iter()
        .map(|(_, month, _)| {
            usize::from(*month)
                .checked_sub(1)
                .filter(|index| *index < MONTHS_PER_YEAR)
        })
        .collect();

    let mut accs = [MonthAcc::default(); MONTHS_PER_YEAR];
    accumulate(&days.t_max_c, &months, &mut accs, |acc, value| {
        acc.t_max.add(value);
    });
    accumulate(&days.t_min_c, &months, &mut accs, |acc, value| {
        acc.t_min.add(value);
    });
    accumulate(&days.precip_mm, &months, &mut accs, |acc, value| {
        acc.precip.add(value);
        if value >= WET_DAY_MM {
            acc.wet += 1;
        }
    });
    accumulate(&days.snowfall_cm, &months, &mut accs, |acc, value| {
        acc.snow.add(value);
    });
    accumulate(&days.cloud_cover_pct, &months, &mut accs, |acc, value| {
        acc.cloud.add(value);
    });
    accumulate(&days.rel_humidity_pct, &months, &mut accs, |acc, value| {
        acc.humidity.add(value);
    });
    accumulate(&days.wind_speed_max_ms, &months, &mut accs, |acc, value| {
        acc.speed.add(value);
    });
    accumulate_wind(
        &days.wind_dir_dominant_deg,
        &days.wind_speed_max_ms,
        &months,
        &mut accs,
    );
    accumulate_snow(&days.precip_mm, &days.snowfall_cm, &months, &mut accs);
    check_months(&accs)?;

    let mut wet_days = Monthly::default();
    for (slot, acc) in wet_days.iter_mut().zip(&accs) {
        *slot = share(days_as_f64(acc.wet), days_as_f64(acc.precip.count));
    }
    let mut snow_share = Monthly::default();
    for (slot, acc) in snow_share.iter_mut().zip(&accs) {
        *slot = share(acc.snow_water_mm, acc.precip_with_snow);
    }
    let mut wind_dir_deg = Monthly::default();
    for (slot, acc) in wind_dir_deg.iter_mut().zip(&accs) {
        *slot = wind_direction(acc.wind_x, acc.wind_z);
    }

    Ok(RealWeather {
        source: source.to_string(),
        fetched_year,
        lat,
        lon,
        ref_elevation_m,
        t_max_c: means(&accs, |acc| &acc.t_max),
        t_min_c: means(&accs, |acc| &acc.t_min),
        wet_days,
        snow_share,
        cloud_cover: means(&accs, |acc| &acc.cloud).map(|pct| share(pct, 100.0)),
        rel_humidity: means(&accs, |acc| &acc.humidity).map(|pct| share(pct, 100.0)),
        wind_dir_deg,
        wind_speed_ms: means(&accs, |acc| &acc.speed).map(|speed| speed.max(0.0)),
    })
}

/// What the days of one month add up to.
#[derive(Debug, Clone, Copy, Default)]
struct MonthAcc {
    /// The maximum temperatures of the month's valid days.
    t_max: Column,
    /// The minimum temperatures of the month's valid days.
    t_min: Column,
    /// The precipitation of the month's valid days.
    precip: Column,
    /// The snowfall of the month's valid days.
    snow: Column,
    /// The cloud cover of the month's valid days.
    cloud: Column,
    /// The relative humidity of the month's valid days.
    humidity: Column,
    /// The maximum wind speed of the month's valid days.
    speed: Column,
    /// How many of the month's days had at least [`WET_DAY_MM`] of precipitation.
    wet: usize,
    /// The precipitation of the days that have a snowfall, in millimetres.
    precip_with_snow: f64,
    /// The water equivalent of the snowfall of the same days, in millimetres.
    snow_water_mm: f64,
    /// The sum of the unit vectors of the days' wind directions, each weighted by its speed, x east.
    wind_x: f64,
    /// See [`MonthAcc::wind_x`]: z north.
    wind_z: f64,
    /// How many of the month's days had a wind direction.
    wind_days: usize,
}

/// The sum and the number of values of one column in one month.
#[derive(Debug, Clone, Copy, Default)]
struct Column {
    /// The sum of the values added.
    sum: f64,
    /// How many values were added.
    count: usize,
}

impl Column {
    /// Adds one value.
    fn add(&mut self, value: f64) {
        self.sum += value;
        self.count += 1;
    }

    /// The mean of the values added, `None` without one.
    fn mean(&self) -> Option<f64> {
        if self.count == 0 {
            return None;
        }
        Some(self.sum / days_as_f64(self.count))
    }
}

/// A count of days as a number, for the arithmetic of the means.
fn days_as_f64(count: usize) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "30 years have about 11 000 days, far inside the exact range of f64"
    )]
    let count = count as f64;
    count
}

/// `part` over `whole` as a share from 0 to 1, 0 for an empty `whole`.
fn share(part: f64, whole: f64) -> f64 {
    if !part.is_finite() || !whole.is_finite() || whole <= 0.0 {
        return 0.0;
    }
    (part / whole).clamp(0.0, 1.0)
}

/// The direction the wind comes from, in degrees 0 up to 360, of a speed-weighted vector sum.
///
/// `x` points east and `z` north. A sum that does not point anywhere (no day had a direction, or the days
/// cancelled out) gives 0. The result of `rem_euclid` can be exactly 360 for a tiny negative angle, which the
/// table must not hold, so that value becomes 0.
fn wind_direction(x: f64, z: f64) -> f64 {
    let length = x.hypot(z);
    if !length.is_finite() || length <= 0.0 {
        return 0.0;
    }
    let degrees = x.atan2(z).to_degrees().rem_euclid(360.0);
    if degrees >= 360.0 { 0.0 } else { degrees }
}

/// Refuses columns that are not one entry per day.
fn one_entry_per_day(days: &DailySeries) -> Result<(), NormalsError> {
    let dated = days.dates.len();
    let columns = [
        days.t_max_c.len(),
        days.t_min_c.len(),
        days.precip_mm.len(),
        days.snowfall_cm.len(),
        days.cloud_cover_pct.len(),
        days.rel_humidity_pct.len(),
        days.wind_speed_max_ms.len(),
        days.wind_dir_dominant_deg.len(),
    ];
    if columns.iter().all(|len| *len == dated) {
        return Ok(());
    }
    Err(NormalsError::Lengths)
}

/// Adds one column to the month accumulators, skipping days without a value and days without a month.
fn accumulate(
    values: &[Option<f64>],
    months: &[Option<usize>],
    accs: &mut [MonthAcc],
    mut add: impl FnMut(&mut MonthAcc, f64),
) {
    for (value, month) in values.iter().zip(months) {
        let (Some(value), Some(month)) = (value, month) else {
            continue;
        };
        if !value.is_finite() {
            continue;
        }
        if let Some(acc) = accs.get_mut(*month) {
            add(acc, *value);
        }
    }
}

/// Adds the unit vectors of the daily wind directions to the month accumulators, weighted by the day's speed.
fn accumulate_wind(
    dirs: &[Option<f64>],
    speeds: &[Option<f64>],
    months: &[Option<usize>],
    accs: &mut [MonthAcc],
) {
    for ((dir, speed), month) in dirs.iter().zip(speeds).zip(months) {
        let (Some(dir), Some(month)) = (dir, month) else {
            continue;
        };
        if !dir.is_finite() {
            continue;
        }
        // A day without a usable speed still has a direction: it then weighs as much as a wind of 1 m/s.
        let weight = match *speed {
            Some(speed) if speed.is_finite() => speed.max(0.0),
            _ => 1.0,
        };
        if let Some(acc) = accs.get_mut(*month) {
            let (sin, cos) = dir.to_radians().sin_cos();
            acc.wind_x += weight * sin;
            acc.wind_z += weight * cos;
            acc.wind_days += 1;
        }
    }
}

/// Adds the snow water equivalent and the precipitation of the days that have both, for [`RealWeather::snow_share`].
fn accumulate_snow(
    precip: &[Option<f64>],
    snow: &[Option<f64>],
    months: &[Option<usize>],
    accs: &mut [MonthAcc],
) {
    for ((precip, snow), month) in precip.iter().zip(snow).zip(months) {
        let (Some(precip), Some(snow), Some(month)) = (precip, snow, month) else {
            continue;
        };
        if !precip.is_finite() || !snow.is_finite() {
            continue;
        }
        if let Some(acc) = accs.get_mut(*month) {
            acc.precip_with_snow += precip;
            acc.snow_water_mm += snow / SNOW_CM_PER_MM_WATER;
        }
    }
}

/// Refuses a month with fewer valid days of a variable than [`MIN_VALID_DAYS_PER_MONTH`].
fn check_months(accs: &[MonthAcc]) -> Result<(), NormalsError> {
    for (index, acc) in accs.iter().enumerate() {
        let columns = [
            ("temperature_2m_max", acc.t_max.count),
            ("temperature_2m_min", acc.t_min.count),
            ("precipitation_sum", acc.precip.count),
            ("snowfall_sum", acc.snow.count),
            ("cloud_cover_mean", acc.cloud.count),
            ("relative_humidity_2m_mean", acc.humidity.count),
            ("wind_speed_10m_max", acc.speed.count),
            ("wind_direction_10m_dominant", acc.wind_days),
        ];
        for (variable, valid) in columns {
            if valid < MIN_VALID_DAYS_PER_MONTH {
                return Err(NormalsError::TooFew {
                    month: month_number(index),
                    variable,
                    valid,
                    needed: MIN_VALID_DAYS_PER_MONTH,
                });
            }
        }
    }
    Ok(())
}

/// The number of the month the accumulator of `index` holds, 1 for January.
fn month_number(index: usize) -> u8 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the index of a month is below twelve"
    )]
    let month = index as u8 + 1;
    month
}

/// The mean of one column over the months, January first, 0 for a month without a value.
fn means(accs: &[MonthAcc], column: impl Fn(&MonthAcc) -> &Column) -> Monthly {
    let mut values = Monthly::default();
    for (slot, acc) in values.iter_mut().zip(accs) {
        *slot = column(acc).mean().unwrap_or(0.0);
    }
    values
}
