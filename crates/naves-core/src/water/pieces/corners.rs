// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corners of the water of the rivers, streams and creeks: a corner that stands over the ground shows that the water is a
//! sheet. It has to lie in the ground, or under or beside other water that is as high.

use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::validate::{Rule, Violation};
use crate::water::network::Reach;
use crate::water::wet::{Sheets, WaterSheet};

/// How far a corner may stand over the ground before it shows, in metres.
pub const CORNER_OVER_M: f64 = 0.05;

/// How far other water may lie under a corner and still cover it, in metres: less is no edge to see from where a player stands.
pub const CORNER_COVER_M: f64 = 0.1;

/// A corner of a sheet of water that shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Corner {
    /// The sheet, by its place in the list.
    pub sheet: usize,
    /// Where it is.
    pub at: Pt,
    /// How far it stands over the ground, or over the water under it, in metres.
    pub over_m: f64,
}

/// The corners of `sheets` that stand more than [`CORNER_OVER_M`] over `ground`, as the game reads it, and that no other
/// sheet covers. A corner off the map is none.
#[must_use]
pub fn shown_corners(sheets: &[WaterSheet], ground: &Heightmap) -> Vec<Corner> {
    let lookup = Sheets::of(sheets);
    let extent = f64::from(ground.size.saturating_sub(1)) * f64::from(ground.cell_m);
    let on_map = |v: f64| v > 0.0 && v < extent;
    let mut out = Vec::new();
    for (index, sheet) in sheets.iter().enumerate() {
        for (along, left) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let along = along * sheet.half_length_m;
            let left = left * sheet.half_width_m;
            let at = (
                sheet.centre.0 + along * sheet.along.0 - left * sheet.along.1,
                sheet.centre.1 + along * sheet.along.1 + left * sheet.along.0,
            );
            if !on_map(at.0) || !on_map(at.1) {
                continue;
            }
            let surface = sheet.surface_m + along * sheet.slope - left * sheet.bank;
            let mut over_m = surface - ground.sample_game(at.0, at.1);
            if !over_m.is_finite() || over_m <= CORNER_OVER_M {
                continue;
            }
            if let Some(other) = lookup.other_than(at, index) {
                if other >= surface - CORNER_COVER_M {
                    continue;
                }
                over_m = over_m.min(surface - other);
            }
            out.push(Corner {
                sheet: index,
                at,
                over_m,
            });
        }
    }
    out
}

/// One [`Rule::WaterCorner`] finding for every reach with corners that show, in the order of `reaches`.
pub(super) fn corner_findings(
    reaches: &[Reach],
    sheets: &[WaterSheet],
    ground: &Heightmap,
) -> Vec<Violation> {
    let shown = shown_corners(sheets, ground);
    let mut of_water: std::collections::BTreeMap<&str, (usize, &Corner)> =
        std::collections::BTreeMap::new();
    for corner in &shown {
        let Some(sheet) = sheets.get(corner.sheet) else {
            continue;
        };
        of_water
            .entry(sheet.water.as_str())
            .and_modify(|(count, worst)| {
                *count += 1;
                if corner.over_m > worst.over_m {
                    *worst = corner;
                }
            })
            .or_insert((1, corner));
    }
    reaches
        .iter()
        .filter_map(|reach| {
            let (count, worst) = of_water.get(reach.id.as_str())?;
            let corners = if *count == 1 {
                "1 corner".to_owned()
            } else {
                format!("{count} corners")
            };
            Some(Violation {
                rule: Rule::WaterCorner,
                at: worst.at,
                message: format!(
                    "{corners} of the water of {} show over the ground, {:.2} m at the worst",
                    reach.id, worst.over_m
                ),
            })
        })
        .collect()
}
