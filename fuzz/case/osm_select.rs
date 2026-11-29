// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// One case of the `osm_select` fuzz target, shared (with `include!`) by the target and by the seed test in
// `crates/naves-core/tests/fuzz_seeds.rs`, so that the two cannot drift apart.
//
// The input bytes are written to a file in a temporary folder and `select` reads that file for a fixed window
// (the one of the `lots` and `water_only` fixtures) with nothing to skip. It must give `Ok` or `Err`, never panic.

mod osm_select_case {
    use naves_core::landcover::GeoWindow;
    use naves_core::osmcopy::select;
    use naves_formats::osm::OsmData;

    /// How many nodes `select` found, or `None` when it refused the bytes (or they could not be written).
    pub fn run(data: &[u8]) -> Option<usize> {
        let dir = tempfile::TempDir::new().ok()?;
        let path = dir.path().join("fuzz.osm.pbf");
        std::fs::write(&path, data).ok()?;
        let window = GeoWindow {
            south: 47.59,
            north: 47.60,
            west: 12.97,
            east: 13.0,
        };
        select(&[path], window, &OsmData::default(), &|_| {})
            .ok()
            .map(|s| s.data.nodes.len())
    }
}
