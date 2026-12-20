// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use naves_core::vegetation::tags::{read_tags, usable};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(tags) = read_tags(text) {
        let catalog: Vec<(String, f64)> = tags.keys().step_by(2).map(|k| (k.clone(), 1.0)).collect();
        let _ = usable(&tags, &catalog);
    }
});
