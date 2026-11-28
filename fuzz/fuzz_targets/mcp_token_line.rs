// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use naves_core::mcp_token::Token;

fuzz_target!(|data: &[u8]| {
    if let Ok(token) = Token::from_hex(&"a".repeat(64)) {
        let _ = token.matches_line(data);
    }
});
