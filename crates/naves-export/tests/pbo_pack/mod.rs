// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Real PBOs packed from synthetic files, for the tests of the catalogs.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::path::Path;

use dayzmake_core::pbo::{PBO, PackOptions};
use dayzmake_core::warning::Warnings;

/// Packs `files` (path inside the archive, bytes) with `prefix` to `root/<pbo>`.
pub fn pack(root: &Path, pbo: &str, prefix: &str, files: &[(&str, Vec<u8>)]) {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("$PBOPREFIX$"), prefix).unwrap();
    for (name, bytes) in files {
        let path = tree.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let mut warnings = Warnings::new();
    let packed =
        PBO::from_directory(tree.path(), &PackOptions::pack(), None, &mut warnings).unwrap();
    let mut bytes = Vec::new();
    packed.write(&mut bytes).unwrap();
    let path = root.join(pbo);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}
