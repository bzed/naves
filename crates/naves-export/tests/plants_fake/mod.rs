// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The fake plant archive of the tests of the build stages.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::path::Path;

use dayzmake_core::pbo::{PBO, PackOptions};
use dayzmake_core::warning::Warnings;
use naves_core::vegetation::tags::{SHIPPED_TAGS, read_tags};
use naves_formats::odol::synthetic::model_bytes;

/// A plant model with a bounding box of 3 m to either side and 10 m up and down around its middle.
fn plant_model() -> Vec<u8> {
    let mut bytes = model_bytes(&[("x", [0.0; 3])]);
    let lods = usize::try_from(u32::from_le_bytes(
        bytes.get(8..12).unwrap().try_into().unwrap(),
    ))
    .unwrap();
    let at = 12 + 4 * lods + 48;
    for (i, v) in [-3.0_f32, -10.0, -3.0, 3.0, 10.0, 3.0].iter().enumerate() {
        bytes
            .get_mut(at + 4 * i..at + 4 * i + 4)
            .unwrap()
            .copy_from_slice(&v.to_le_bytes());
    }
    bytes
}

/// `addons/plants.pbo` of the fake server, with a model for every tag of the shipped tag file that lies in it.
pub fn write_plants(server: &Path) {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("$PBOPREFIX$"), "DZ\\plants").unwrap();
    for path in read_tags(SHIPPED_TAGS).unwrap().keys() {
        let Some(inside) = path.strip_prefix("dz\\plants\\") else {
            continue;
        };
        let file = tree.path().join(inside.replace('\\', "/"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, plant_model()).unwrap();
    }
    let mut warnings = Warnings::new();
    let packed =
        PBO::from_directory(tree.path(), &PackOptions::pack(), None, &mut warnings).unwrap();
    let mut bytes = Vec::new();
    packed.write(&mut bytes).unwrap();
    std::fs::create_dir_all(server.join("addons")).unwrap();
    std::fs::write(server.join("addons/plants.pbo"), bytes).unwrap();
}
