// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]
use libfuzzer_sys::fuzz_target;
use naves_core::landcover::GeoWindow;
use naves_export::treecover_fetch::eu::read_picture;

fuzz_target!(|data: &[u8]| {
    // an answer to a request for 32 x 32 pixels of 0.01 degrees, as the seeds are; reading must never panic
    let asked = GeoWindow {
        south: 47.0,
        west: 12.0,
        north: 47.32,
        east: 12.32,
    };
    if let Ok(pixels) = read_picture(data, asked, (32, 32)) {
        assert_eq!(pixels.len(), 32 * 32);
    }
});
