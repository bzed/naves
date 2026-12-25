// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// One case of the `loot_proto` fuzz target, shared (with `include!`) by the target and by the seed test in
// `crates/naves-export/tests/fuzz_seeds.rs`, so that the two cannot drift apart.
//
// The input is the text of a mission's `mapgroupproto.xml`.

mod loot_proto_case {
    /// The number of loot classes read from `data`; `None` if it is refused.
    pub fn run(data: &[u8]) -> Option<usize> {
        naves_export::mission::parse_loot_classes(&String::from_utf8_lossy(data))
            .ok()
            .map(|classes| classes.len())
    }
}
