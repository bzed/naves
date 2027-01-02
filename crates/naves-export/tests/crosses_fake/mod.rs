// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The game's cross models, faked: boxes of the sizes of the table, in the two archives that hold them.

#![expect(
    clippy::cast_possible_truncation,
    reason = "test helper code; the numbers are tiny"
)]

use naves_core::crosses::CROSS_MODELS;
use naves_export::testing::FakeEnv;
use naves_formats::odol::synthetic::boxed_model_bytes;

use crate::pbo_pack;

/// The bounding centre of every fake cross, which the world file adds to the model.
pub const CENTRE_OF: [f32; 3] = [0.1, 0.5, -0.05];

/// The archives the crosses are in: the archive's file name, the prefix of its files and the class of its
/// `CfgPatches`.
const ARCHIVES: [(&str, &str, &str); 2] = [
    ("structures", "DZ\\structures", "DZ_Structures"),
    (
        "structures_bliss",
        "DZ\\structures_bliss",
        "DZ_Structures_Bliss",
    ),
];

/// The archives of the crosses, on the client and the server; `grow` widens every model, and the models in `without`
/// (by their game paths) are left out.
pub fn write_cross_models(env: &FakeEnv, grow: f64, without: &[&str]) {
    let client = env.steam.join("steamapps/common/DayZ");
    for (pbo, prefix, addon) in ARCHIVES {
        let below = format!("{}\\", prefix.to_ascii_lowercase());
        let mut files: Vec<(String, Vec<u8>)> = CROSS_MODELS
            .iter()
            .filter(|m| m.path.starts_with(&below) && !without.contains(&m.path))
            .map(|m| {
                let inside = m.path.strip_prefix(&below).unwrap_or(m.path);
                // the box around the author's zero, less the centre the model file holds
                let local = |p: [f64; 3], extra: f64| -> [f32; 3] {
                    [
                        (p[0] + extra) as f32 - CENTRE_OF[0],
                        p[1] as f32 - CENTRE_OF[1],
                        p[2] as f32 - CENTRE_OF[2],
                    ]
                };
                let bytes =
                    boxed_model_bytes(local(m.shape.min, 0.0), local(m.shape.max, grow), CENTRE_OF);
                (inside.replace('\\', "/"), bytes)
            })
            .collect();
        files.push((
            "config.cpp".to_string(),
            format!("class CfgPatches {{ class {addon} {{ requiredAddons[] = {{}}; }}; }};\n")
                .into_bytes(),
        ));
        let files: Vec<(&str, Vec<u8>)> = files
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.clone()))
            .collect();
        pbo_pack::pack(&client, &format!("Addons/{pbo}.pbo"), prefix, &files);
        pbo_pack::pack(&env.server, &format!("addons/{pbo}.pbo"), prefix, &files);
    }
}
