// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water a build has laid, read back from its objects.

use naves_core::water::wet::WaterSheet;
use naves_export::generate::Generated;

/// The laid pieces of the rivers and streams of a build, as the middle, the direction, the half length and width on the map,
/// the height of the water in the middle and its rise along and to the right.
pub fn laid_water(on: &Generated) -> Vec<WaterSheet> {
    let tilts = on.pitches.iter().zip(&on.rolls);
    on.objects
        .iter()
        .zip(&on.heights)
        .zip(tilts)
        .filter_map(|((object, height), (pitch, roll))| {
            // the models are named after their class, their width and their length
            let name = object.model.strip_suffix(".p3d").unwrap_or(&object.model);
            let name = name.rsplit('\\').next()?;
            let (class, size) = name.split_once('_')?;
            let below = match class {
                "river" => 0.17,
                "stream" => 0.09,
                _ => return None,
            };
            let (width, length) = size.split_once('_')?;
            let (width, length): (f64, f64) = (width.parse().ok()?, length.parse().ok()?);
            let (sin, cos) = object.yaw.sin_cos();
            Some(WaterSheet {
                water: String::new(),
                centre: (object.x, object.y),
                along: (sin, cos),
                half_length_m: length * object.scale * pitch.cos() / 2.0,
                half_width_m: width * object.scale / 2.0,
                surface_m: f64::from(*height) + below * object.scale,
                slope: pitch.tan(),
                bank: -roll.tan() / pitch.cos(),
            })
        })
        .collect()
}
