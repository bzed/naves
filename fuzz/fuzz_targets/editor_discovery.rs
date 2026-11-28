// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use naves_core::editor_discovery::parse;

fuzz_target!(|data: &[u8]| {
    if let Ok(file) = parse(data) {
        // what is accepted writes and reads back the same
        assert_eq!(parse(file.to_json().as_bytes()), Ok(file));
    }
});
