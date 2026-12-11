// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Railways: the numbers every rail stage shares.

/// The steepest grade of a railway (rise over run): 4 %.
///
/// Real mainlines stay far below it (1 to 2.5 %); 4 % is the most a branch or a mountain line takes. It is the
/// `grade_ceiling` of both rail families (see [`crate::limits::grade_ceiling`]).
pub const RAIL_MAX_GRADE: f64 = 0.04;

/// Whether railways are built: off until the rail stages were checked in the game (spec 5.9).
///
/// Read through `naves_export::generate::Stages::rail`. With it off no rail feature reaches the build and the output
/// is the same as without the railway in the OpenStreetMap data.
pub const RAIL_ENABLED: bool = false;

/// The largest change of grade (rise over run) between two neighbouring rail pieces: 0.5 % (spec 5.2).
pub const RAIL_GRADE_CHANGE: f64 = 0.005;

/// The run over which a change of grade of [`RAIL_GRADE_CHANGE`] is allowed where the track is not made of pieces: the
/// grid height solve measures the grade at samples half a terrain cell apart and allows a change of grade there of
/// [`RAIL_GRADE_CHANGE`] times the run between the samples over this length, 25 m, the longest common straight of the
/// standard track set, so that the vertical curvature is that of a 0.5 % break at every 25 m piece. A design choice.
pub const RAIL_GRADE_CHANGE_RUN_M: f64 = 25.0;

/// A cut or fill higher than this, in metres, is reported as `rail_earthwork_large` (spec 5.2).
pub const RAIL_EARTHWORK_REPORT_M: f64 = 10.0;

/// The width of the bed of a single track, in map metres at game size (not scaled): 6 m (spec 5.2, "Track bed").
pub const RAIL_BED_SINGLE_M: f64 = 6.0;

/// The width of the bed of a double track, in map metres at game size (not scaled): 10.5 m (spec 5.2).
pub const RAIL_BED_DOUBLE_M: f64 = 10.5;

/// The slope of a cut beside a track as vertical over horizontal: 1:1.5, the walls rise one metre per 1.5 m (spec 5.2).
pub const RAIL_CUT_SLOPE: f64 = 1.0 / 1.5;

/// The slope of a fill beside a track as vertical over horizontal: 1:2 (spec 5.2).
pub const RAIL_FILL_SLOPE: f64 = 0.5;

/// A road and a rail cross level when their heights differ by no more than this, in metres: 1.5 m (spec 5.3).
pub const LEVEL_CROSSING_MAX_M: f64 = 1.5;

/// The clearance of a road bridge over a rail, in metres: 5.5 m (spec 5.3). A rail over a road uses
/// [`crate::profile::BRIDGE_CLEARANCE_M`].
pub const RAIL_CLEARANCE_M: f64 = 5.5;

/// The length of a platform when OpenStreetMap gives none, in real metres (scaled with the map like any length
/// along a line): 60 m (spec 5.2).
pub const RAIL_PLATFORM_M: f64 = 60.0;

/// The width of the painted path on an abandoned trackbed, in metres (spec 5.2).
pub const TRACKBED_PATH_M: f64 = 3.0;

/// The `gauge` in millimetres below which a line uses the small track set: standard gauge is 1435 mm (spec 5.2).
pub const STANDARD_GAUGE_MM: f64 = 1435.0;

/// Whether the track pieces are pitched to the grade of the rail profile, as rigid models, or left to drape on the
/// terrain like road pieces: `false`, draping (spec 5.2, "Does track drape?").
///
/// Whether track drapes in the game is not known until the first build is looked at in the game (Task 12 sets this).
/// With `false` a piece stands at the profile height at its origin and is not tilted; with `true` it is also tilted by
/// [`pitch_of_grade`] of the profile's grade along the piece (see `naves_core::objects::piece_transform_pitched`).
pub const PITCH_PIECES: bool = false;

/// The pitch angle in radians, nose up when the track climbs, of a piece on a profile with `grade` (rise over run).
#[must_use]
pub fn pitch_of_grade(grade: f64) -> f64 {
    grade.atan()
}
