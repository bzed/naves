// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use naves_export::building_catalog::shape::{meshes, shape_of};

fuzz_target!(|data: &[u8]| {
    // the models of mods: an error, no shape, or one of plain numbers, never a panic
    if let Ok(Some(meshes)) = meshes(data)
        && let Some(shape) = shape_of(&meshes)
    {
        assert!(shape.height.is_finite() && shape.depth >= 0.0);
        for entrance in &shape.entrances {
            assert!((entrance.dir.0.hypot(entrance.dir.1) - 1.0).abs() < 1e-6);
            assert!(entrance.at.0.is_finite() && entrance.at.1.is_finite());
        }
    }
});
