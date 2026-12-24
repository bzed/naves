// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use naves_export::staged_models::bounding_centre;

fuzz_target!(|data: &[u8]| {
    // the models of mods: an error or a centre within the bound, never a panic
    if let Ok(centre) = bounding_centre(data) {
        assert!(centre.iter().all(|c| c.is_finite()));
    }
});
