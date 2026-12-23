// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]
use libfuzzer_sys::fuzz_target;
use naves_export::treecover_fetch::hansen::read_tile;

fuzz_target!(|data: &[u8]| {
    // a tile of 16 x 16 pixels, as the seeds are; reading must never panic
    if let Ok(pixels) = read_tile(std::io::Cursor::new(data), 16, 2..14, 3..11) {
        assert_eq!(pixels.len(), 12 * 8);
    }
});
