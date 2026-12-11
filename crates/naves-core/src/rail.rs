// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Railways: the numbers every rail stage shares.

/// The steepest grade of a railway (rise over run): 4 %.
///
/// Real mainlines stay far below it (1 to 2.5 %); 4 % is the most a branch or a mountain line takes. It is the
/// `grade_ceiling` of both rail families (see [`crate::limits::grade_ceiling`]).
pub const RAIL_MAX_GRADE: f64 = 0.04;
