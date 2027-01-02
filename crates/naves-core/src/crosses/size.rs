// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How big a cross is (issue #140): the `height` of OpenStreetMap where it is a sane size, else the seed of the
//! place, and taller for the summits that stand far over their ring.

use std::ops::RangeInclusive;

use crate::fill::poisson::unit;
use crate::fill::rng::rng_for;

use super::CrossInput;

/// The least a cross is ever high, in metres.
pub const LEAST_M: f64 = 2.0;

/// The most a cross is high that the seed decides, in metres.
pub const SEEDED_MOST_M: f64 = 3.0;

/// The least a tall summit cross is high, in metres.
pub const TALL_LEAST_M: f64 = 4.0;

/// The most a tall summit cross is high, in metres.
pub const TALL_MOST_M: f64 = 4.5;

/// A `height` tag between these is the size of a cross; nothing else is.
pub const SANE_HEIGHT_M: RangeInclusive<f64> = 1.0..=12.0;

/// How high the cross of the place `feature` is: its `height` tag if that is a sane size of a cross, times the map's
/// height scale and never under [`LEAST_M`]; else [`LEAST_M`] to [`SEEDED_MOST_M`] by the seed of the place, and
/// [`TALL_LEAST_M`] to [`TALL_MOST_M`] for a summit `tall` stands for.
#[must_use]
pub(super) fn height_m(
    input: &CrossInput<'_>,
    tag: Option<&str>,
    feature: &str,
    tall: bool,
) -> f64 {
    if let Some(height) = sane(tag) {
        return (height * input.project.scale.height).max(LEAST_M);
    }
    let mut rng = rng_for(
        input.project.vegetation.seed,
        &["cross-size", feature],
        (0, 0),
    );
    let pick = unit(&mut rng);
    if tall {
        TALL_LEAST_M + pick * (TALL_MOST_M - TALL_LEAST_M)
    } else {
        LEAST_M + pick * (SEEDED_MOST_M - LEAST_M)
    }
}

/// The metres of a `height` tag that a cross may have: its first word as a number, within [`SANE_HEIGHT_M`].
#[must_use]
pub(super) fn sane(tag: Option<&str>) -> Option<f64> {
    let value: f64 = tag?.split_whitespace().next()?.parse().ok()?;
    (value.is_finite() && SANE_HEIGHT_M.contains(&value)).then_some(value)
}
