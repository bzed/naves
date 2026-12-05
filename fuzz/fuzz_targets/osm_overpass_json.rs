// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use naves_export::osm_fetch::osm_from_overpass_json;

fuzz_target!(|data: &[u8]| {
    // the answer of the Overpass API is untrusted: whatever it holds must not panic
    if let Ok((data, skipped)) = osm_from_overpass_json(data) {
        // the counter is only a number, but the elements must stay consistent with what was read
        let _ = (
            data.nodes.len(),
            data.ways.len(),
            data.relations.len(),
            skipped,
        );
    }
});
