// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;

include!("../case/loot_proto.rs");

fuzz_target!(|data: &[u8]| {
    // the server's mission files are untrusted input: any text is read or refused, never a panic
    let _ = loot_proto_case::run(data);
});
