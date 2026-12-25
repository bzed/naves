// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;

include!("../case/fit_cache_read.rs");

fuzz_target!(|data: &[u8]| {
    // the file of the fits kept between builds is untrusted input: it is read, never trusted
    let _ = fit_cache_read_case::run(data);
});
