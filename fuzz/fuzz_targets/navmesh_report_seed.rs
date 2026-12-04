// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // `build/report.json` is untrusted input: a seed is found in it or it has none, and neither panics
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = naves_export::navmesh::seed_of_report(text);
    }
});
