// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use std::sync::Once;

use libfuzzer_sys::fuzz_target;
use naves_core::osmdata::read_copy_from_bytes;

static QUIET_PANICS: Once = Once::new();

fuzz_target!(|data: &[u8]| {
    // As in `osm_read`: libFuzzer's panic hook would abort before the guard around the decoder can turn a panic
    // inside `osmpbf` into an error.
    QUIET_PANICS.call_once(|| std::panic::set_hook(Box::new(|_| {})));
    let _ = read_copy_from_bytes(data);
});
