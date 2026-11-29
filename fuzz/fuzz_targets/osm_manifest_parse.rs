// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use std::path::Path;

use libfuzzer_sys::fuzz_target;
use naves_core::osmcopy::{covers, parse_manifest};

fuzz_target!(|data: &[u8]| {
    if let Ok(manifest) = parse_manifest(&String::from_utf8_lossy(data), Path::new("copy.toml")) {
        // the windows of an accepted manifest may be anything, also NaN: asking must not panic
        if let Some(first) = manifest.import.first() {
            let _ = covers(&manifest, first.window);
        }
    }
});
