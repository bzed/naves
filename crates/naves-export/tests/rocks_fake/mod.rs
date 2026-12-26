// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The game's rock models, faked: boxes of the sizes of the table.

use naves_core::rocks::{BIG_ROCK_MODELS, STONE_MODELS};
use naves_export::testing::FakeEnv;
use naves_formats::odol::synthetic::boxed_model_bytes;

use crate::pbo_pack;

/// The bounding centre of every fake rock.
pub const CENTRE_OF: [f32; 3] = [0.3, 1.5, -0.2];

/// The archives of the rocks, on the client and the server; `grow` widens every model, and the model `without` is
/// left out.
pub fn write_rock_models(env: &FakeEnv, grow: f64, without: &str) {
    let client = env.steam.join("steamapps/common/DayZ");
    for (pbo, prefix, addon) in [
        ("rocks", "DZ\\rocks", "DZ_Rocks"),
        ("rocks_bliss", "DZ\\rocks_bliss", "DZ_Rocks_Bliss"),
    ] {
        let below = format!("{}\\", prefix.to_ascii_lowercase());
        let mut files: Vec<(String, Vec<u8>)> = STONE_MODELS
            .iter()
            .chain(&BIG_ROCK_MODELS)
            .filter(|m| m.path != without)
            .filter_map(|m| {
                let inside = m.path.strip_prefix(&below)?;
                let local = |p: [f64; 3], extra: f64| {
                    #[expect(clippy::cast_possible_truncation, reason = "small test sizes")]
                    let v = [
                        (p[0] + extra) as f32 - CENTRE_OF[0],
                        p[1] as f32 - CENTRE_OF[1],
                        p[2] as f32 - CENTRE_OF[2],
                    ];
                    v
                };
                let bytes =
                    boxed_model_bytes(local(m.shape.min, 0.0), local(m.shape.max, grow), CENTRE_OF);
                Some((inside.replace('\\', "/"), bytes))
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
