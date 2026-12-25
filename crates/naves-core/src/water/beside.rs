// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What looks wrong beside the water that is laid, measured on what was built like [`crate::water::wet`]: the edges of the
//! lakes that hang over the ground ([`hanging_edges`]).

use crate::corridor::Pt;
use crate::water::pieces::{OTHER_WATER_M, SHEET_SHOWS_M};
use crate::water::wet::{Sheets, WaterSheet};

/// How far apart the places are that are read along the edge of a plane, in metres.
const STEP_M: f64 = 0.5;

/// How far outside a plane the next sheet is looked for, in metres.
const OUTSIDE_M: f64 = 0.05;

/// The most places read along one side of a plane.
const STEPS_MAX: f64 = 10_000.0;

/// A stretch of the edge of a lake that hangs over the ground.
#[derive(Debug, Clone, PartialEq)]
pub struct HangingEdge {
    /// The lake.
    pub lake: String,
    /// The worst place.
    pub at: Pt,
    /// How long it is, in metres.
    pub length_m: f64,
    /// How far over the ground it hangs at the worst place, in metres.
    pub hang_m: f64,
}

/// The stretches of the edges of the planes among `sheets` that stand more than [`SHEET_SHOWS_M`] over `ground`, a single
/// corner too, in the order of the sheets. `lake` tells the sheets of the lakes from the others. An edge with
/// other water at about its height beyond it is no edge.
#[must_use]
pub fn hanging_edges(
    sheets: &[WaterSheet],
    lake: &dyn Fn(&str) -> bool,
    ground: &dyn Fn(Pt) -> f64,
) -> Vec<HangingEdge> {
    let all = Sheets::of(sheets);
    let mut out = Vec::new();
    for sheet in sheets.iter().filter(|sheet| lake(&sheet.water)) {
        for (along, across) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            // the middle of the side, out along its normal, and the way along it
            let place = |out_m: f64, s: f64| {
                let u = along * (sheet.half_length_m + out_m) + across * s * sheet.half_length_m;
                let v = across * (sheet.half_width_m + out_m) + along * s * sheet.half_width_m;
                (
                    sheet.centre.0 + u * sheet.along.0 - v * sheet.along.1,
                    sheet.centre.1 + u * sheet.along.1 + v * sheet.along.0,
                )
            };
            let length = 2.0
                * if across == 0.0 {
                    sheet.half_width_m
                } else {
                    sheet.half_length_m
                };
            if !(length.is_finite() && length > 0.0) {
                continue;
            }
            let count = (length / STEP_M).ceil().clamp(1.0, STEPS_MAX);
            let mut run: Option<HangingEdge> = None;
            let mut k = 0.0;
            // from corner to corner, both among the places
            while k <= count {
                let s = 2.0 * k / count - 1.0;
                k += 1.0;
                let at = place(0.0, s);
                let hang = sheet.surface_m - ground(at);
                let goes_on = all
                    .at(place(OUTSIDE_M, s))
                    .is_some_and(|(surface, _)| surface > sheet.surface_m - OTHER_WATER_M);
                if !hang.is_finite() || hang <= SHEET_SHOWS_M || goes_on {
                    out.extend(run.take());
                    continue;
                }
                let run = run.get_or_insert_with(|| HangingEdge {
                    lake: sheet.water.clone(),
                    at,
                    length_m: 0.0,
                    hang_m: 0.0,
                });
                run.length_m += length / count;
                if hang > run.hang_m {
                    run.hang_m = hang;
                    run.at = at;
                }
            }
            out.extend(run.take());
        }
    }
    out
}
