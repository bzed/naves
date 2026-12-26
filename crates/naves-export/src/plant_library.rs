// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Náves' own plant models (plant models design 5): where they are in the game, their size and how they follow the
//! slope, and the files of their addon, which the program carries (`models/`).

use std::path::Path;

use dayzmake_core::pbo::PBO;

use crate::geotiff_write::write_atomic;

/// How a plant follows the slope: this share of it, up to `max_deg`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlopeRule {
    /// The part of the slope angle that the plant turns by, 0 to 1.
    pub share: f64,
    /// The most it turns, in degrees.
    pub max_deg: f64,
}

/// One model of the library.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LibraryModel {
    /// The model as the game names it: lower case, backslashes.
    pub path: &'static str,
    /// The lower corner of the bounding box as the built model gives it (the y axis points up). Like the boxes of the
    /// game's models it is around the model's bounding centre, not around the point on the ground.
    pub bbox_min: [f32; 3],
    /// The upper corner of the bounding box.
    pub bbox_max: [f32; 3],
    /// The bounding centre as the built model gives it, from the point on the ground.
    pub centre: [f32; 3],
    /// How the plant follows the slope.
    pub slope: SlopeRule,
}

/// What the library is called as a source of models.
pub const LIBRARY_NAME: &str = "Náves plants";

/// The addon of the library: its `CfgPatches` class in `config.cpp`.
pub const LIBRARY_ADDON: &str = "Naves_Plants";

/// The archive of the library in the mod's `addons` folder.
pub const LIBRARY_PBO: &str = "naves_plants.pbo";

/// The path of the library's files in the game.
pub const LIBRARY_PREFIX: &str = "naves\\plants";

/// A file below `models/`, under the name it has below [`LIBRARY_PREFIX`].
macro_rules! file {
    ($name:expr, $from:expr) => {
        (
            $name,
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/", $from)).as_slice(),
        )
    };
}

/// A file of the built mountain pine.
macro_rules! mugo {
    ($name:literal) => {
        file!(
            concat!("pinus_mugo/", $name),
            concat!("pinus_mugo/built/", $name)
        )
    };
}

/// The files of the addon, path below [`LIBRARY_PREFIX`] with `/`, sorted by path.
pub const LIBRARY_FILES: &[(&str, &[u8])] = &[
    file!("config.cpp", "config.cpp"),
    mugo!("b_pinusmugo_flat.p3d"),
    mugo!("b_pinusmugo_full.p3d"),
    mugo!("branches.rvmat"),
    mugo!("far.rvmat"),
    mugo!("foliage.rvmat"),
    mugo!("leaves.rvmat"),
    mugo!("pinusmugo_bark_co.paa"),
    mugo!("pinusmugo_bark_no.paa"),
    mugo!("pinusmugo_branch_ca.paa"),
    mugo!("pinusmugo_branch_mca.paa"),
    mugo!("pinusmugo_branch_no.paa"),
    mugo!("pinusmugo_branch_wind_co.paa"),
    mugo!("pinusmugo_ca.paa"),
    mugo!("pinusmugo_flat_far_ca.paa"),
    mugo!("pinusmugo_full_far_ca.paa"),
    mugo!("pinusmugo_mca.paa"),
    mugo!("pinusmugo_no.paa"),
    mugo!("pinusmugo_wind_co.paa"),
    mugo!("trunk.rvmat"),
    mugo!("wood.rvmat"),
];

/// The models of the library.
pub const LIBRARY: [LibraryModel; 2] = [
    LibraryModel {
        path: "naves\\plants\\pinus_mugo\\b_pinusmugo_flat.p3d",
        bbox_min: [-1.5, -0.65, -1.5],
        bbox_max: [1.5, 0.65, 1.5],
        centre: [0.0, 0.35, 0.0],
        slope: SlopeRule {
            share: 1.0,
            max_deg: 35.0,
        },
    },
    LibraryModel {
        path: "naves\\plants\\pinus_mugo\\b_pinusmugo_full.p3d",
        bbox_min: [-1.75, -1.4, -1.75],
        bbox_max: [1.75, 1.4, 1.75],
        centre: [0.0, 1.1, 0.0],
        slope: SlopeRule {
            share: 0.5,
            max_deg: 15.0,
        },
    },
];

/// The model of the library that `path` names, in any case, with `/` or `\`.
#[must_use]
pub fn library_model(path: &str) -> Option<&'static LibraryModel> {
    let named = |own: &str| {
        own.len() == path.len()
            && own
                .bytes()
                .zip(path.bytes())
                .all(|(own, b)| own.eq_ignore_ascii_case(&if b == b'/' { b'\\' } else { b }))
    };
    LIBRARY.iter().find(|m| named(m.path))
}

/// Keeps an archive of the library as `addons/`[`LIBRARY_PBO`] below `root`, for what reads models from archives. It is
/// written only when it is not there or is not the one of this program, so that an index of it stays current. A world
/// gets an archive of its own, which the build packs and signs.
pub(crate) fn keep_archive(root: &Path) -> std::io::Result<()> {
    let mut pbo = PBO::new();
    pbo.set_header_extension("prefix", LIBRARY_PREFIX);
    for (name, bytes) in LIBRARY_FILES {
        pbo.insert_entry(*name, bytes.to_vec())?;
    }
    let mut archive = Vec::new();
    pbo.write(&mut archive)?;
    keep_file(&root.join("addons").join(LIBRARY_PBO), &archive, |path| {
        write_atomic(path, &archive).map_err(std::io::Error::other)
    })
}

/// Has `write` make the file `path` unless it holds `bytes` already. A write that fails is no error when the file holds
/// them afterwards: another Náves may have written it, or have it open, at the same time.
fn keep_file(
    path: &Path,
    bytes: &[u8],
    write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let is_kept = || std::fs::read(path).is_ok_and(|there| there == bytes);
    if is_kept() {
        return Ok(());
    }
    write(path).or_else(|why| if is_kept() { Ok(()) } else { Err(why) })
}

/// Writes every file of [`LIBRARY_FILES`] below `dest`, and makes the folders it needs.
///
/// # Errors
/// A folder or a file cannot be written. Each file is whole or as it was before.
pub fn write_library(dest: &Path) -> std::io::Result<()> {
    for (name, bytes) in LIBRARY_FILES {
        write_atomic(&dest.join(name), bytes).map_err(std::io::Error::other)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_counts_when_the_right_file_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pbo");
        let fails_after = |there: &'static [u8]| {
            move |path: &Path| {
                std::fs::write(path, there)?;
                Err(std::io::Error::other("in use"))
            }
        };
        assert!(keep_file(&path, b"new", fails_after(b"old")).is_err());
        // another program wrote it meanwhile
        keep_file(&path, b"new", fails_after(b"new")).unwrap();
    }
}
