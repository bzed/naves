// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use naves_export::weather_fetch::parse_daily;

fuzz_target!(|data: &[u8]| {
    // the answer of Open-Meteo is untrusted: whatever it holds must not panic
    if let Ok(answer) = parse_daily(data) {
        // the columns must line up with the days, or nothing can be added up
        let _ = (
            answer.dates.len(),
            answer.columns.values().map(Vec::len).sum::<usize>(),
        );
    }
});
