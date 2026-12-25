// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use naves_export::building_catalog::parse_tags;

fuzz_target!(|data: &[u8]| {
    // an error or tags within their ranges, never a panic
    if let Ok(text) = std::str::from_utf8(data)
        && let Ok(tags) = parse_tags(text)
    {
        for tag in tags.models.values() {
            assert!(tag.weight.is_none_or(|w| (0.0..=10.0).contains(&w)));
            assert!(tag.floor.is_none_or(|y| (-5.0..=5.0).contains(&y)));
            for entrance in tag.entrances.iter().flatten() {
                assert!((entrance.dir.0.hypot(entrance.dir.1) - 1.0).abs() < 1e-6);
                assert!(entrance.at.0.is_finite() && entrance.at.1.is_finite());
            }
        }
    }
});
