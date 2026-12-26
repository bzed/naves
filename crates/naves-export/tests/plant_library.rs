// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The library of Náves' own plant models: what it ships is what `models/` holds.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "helpers of the tests; failing loudly is the point"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};

use dayzmake_core::odol::Odol;
use dayzmake_core::p3d::P3D;
use dayzmake_core::p3d::check::{CheckOptions, Severity};
use dayzmake_core::rvmat::Rvmat;
use naves_export::plant_library::{
    LIBRARY, LIBRARY_FILES, LIBRARY_PREFIX, library_model, write_library,
};
use sha2::{Digest, Sha256};

/// The game's files that the models and materials may name.
const GAME_FILES: [&str; 3] = [
    "dz\\data\\data\\penetration\\coniferfoliage.bisurf",
    "dz\\data\\data\\penetration\\wood.bisurf",
    "dz\\plants\\tree\\data\\t_piceaabies_lod1_dxt5.paa",
];

/// The visual levels and the most triangles of each.
const LEVELS: [(f32, usize); 4] = [(1.0, 2000), (2.0, 1000), (3.0, 450), (4.0, 12)];

fn models() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models")
}

/// The plant folders of `models/`: those with results in `built/`.
fn plants() -> Vec<String> {
    let mut plants: Vec<String> = std::fs::read_dir(models())
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.path().join("built").is_dir())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    plants.sort();
    assert_ne!(plants, Vec::<String>::new());
    plants
}

/// The names of the files in `folder`, sorted. It holds no folders.
fn files(folder: &Path) -> BTreeSet<String> {
    std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let path = entry.path();
            assert!(entry.file_type().unwrap().is_file(), "{}", path.display());
            entry.file_name().into_string().unwrap()
        })
        .collect()
}

/// The scripts of `folder` that a build runs, as their names: every `.py` but the tests.
fn scripts(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| has_extension(name, "py") && !name.starts_with("test_"))
        .collect()
}

fn has_extension(name: &str, extension: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// The file name of a model of the library, below its plant folder.
fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap()
}

fn shipped(name: &str) -> &'static [u8] {
    LIBRARY_FILES
        .iter()
        .find(|(own, _)| *own == name)
        .unwrap_or_else(|| panic!("{name} is not shipped"))
        .1
}

fn built(path: &str) -> Odol {
    let name = format!("pinus_mugo/{}", file_name(path));
    Odol::read(&mut Cursor::new(shipped(&name))).unwrap()
}

fn source(path: &str) -> P3D {
    let file = models().join("pinus_mugo/source").join(file_name(path));
    P3D::read(&mut BufReader::new(File::open(file).unwrap())).unwrap()
}

#[test]
fn every_file_of_built_is_in_the_library() {
    let mut expected = BTreeMap::new();
    expected.insert(
        "config.cpp".to_owned(),
        std::fs::read(models().join("config.cpp")).unwrap(),
    );
    for plant in plants() {
        let built = models().join(&plant).join("built");
        for name in files(&built) {
            if name != "SOURCES.sha256" {
                let bytes = std::fs::read(built.join(&name)).unwrap();
                expected.insert(format!("{plant}/{name}"), bytes);
            }
        }
    }
    let names: Vec<&str> = LIBRARY_FILES.iter().map(|(name, _)| *name).collect();
    // the map is sorted by name, so this also checks the order of the list
    assert_eq!(names, expected.keys().collect::<Vec<_>>());
    for (name, bytes) in &expected {
        assert!(shipped(name) == bytes, "{name} is not the file of models/");
    }
}

#[test]
fn a_model_is_found_in_any_case() {
    for model in &LIBRARY {
        for name in [
            model.path.to_owned(),
            model.path.to_uppercase(),
            model.path.replace('\\', "/"),
        ] {
            assert_eq!(library_model(&name).unwrap(), model, "{name}");
        }
    }
    assert!(library_model("dz\\plants\\bush\\b_pinusmugo_flat.p3d").is_none());
}

#[test]
fn every_model_of_the_library_is_shipped_under_its_path() {
    for model in &LIBRARY {
        let below = model
            .path
            .strip_prefix(LIBRARY_PREFIX)
            .and_then(|p| p.strip_prefix('\\'))
            .unwrap();
        assert_ne!(shipped(&below.replace('\\', "/")), b"");
    }
}

#[test]
fn the_sizes_are_those_of_the_models() {
    for model in &LIBRARY {
        let odol = built(model.path);
        for (own, read) in [
            (model.bbox_min, odol.bbox_min),
            (model.bbox_max, odol.bbox_max),
            (model.centre, odol.bounding_center),
        ] {
            for (a, b) in own.iter().zip(read) {
                assert!((a - b).abs() < 1e-4, "{}: {own:?} != {read:?}", model.path);
            }
        }
    }
}

#[test]
fn the_shipped_models_are_made_from_the_sources() {
    for plant in plants() {
        let folder = models().join(&plant);
        let list = std::fs::read_to_string(folder.join("built/SOURCES.sha256")).unwrap();
        let mut listed = BTreeSet::new();
        for line in list.lines() {
            let (sum, name) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(folder.join(name)).unwrap();
            let mut found = String::new();
            for byte in Sha256::digest(&bytes) {
                write!(found, "{byte:02x}").unwrap();
            }
            assert_eq!(
                found, sum,
                "{plant}: {name} changed: build the models again"
            );
            listed.insert(name.to_owned());
        }
        // what `build.sh` puts into the list: the scripts, those of plantkit, the materials and the editable models
        let mut inputs: BTreeSet<String> = scripts(&folder).into_iter().collect();
        inputs.extend(
            scripts(&models().join("plantkit"))
                .iter()
                .map(|n| format!("../plantkit/{n}")),
        );
        inputs.extend(
            std::fs::read_dir(&folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| has_extension(name, "rvmat")),
        );
        inputs.extend(
            files(&folder.join("source"))
                .iter()
                .map(|n| format!("source/{n}")),
        );
        assert_eq!(listed, inputs, "{plant}: build the models again");
    }
}

#[test]
fn the_shipped_materials_are_those_of_the_plant() {
    for plant in plants() {
        let folder = models().join(&plant);
        for name in files(&folder.join("built")) {
            if has_extension(&name, "rvmat") {
                let shipped = std::fs::read(folder.join("built").join(&name)).unwrap();
                let own = std::fs::read(folder.join(&name)).unwrap();
                assert!(shipped == own, "{plant}/built/{name} is not {plant}/{name}");
            }
        }
    }
}

/// The program embeds these files as they are checked out: with other line ends on one platform, it would ship
/// another mod there.
#[test]
fn the_shipped_text_files_have_no_carriage_returns() {
    for (name, bytes) in LIBRARY_FILES {
        if has_extension(name, "cpp") || has_extension(name, "rvmat") {
            assert!(!bytes.contains(&b'\r'), "{name}");
        }
    }
}

#[test]
fn source_and_shipped_model_have_the_same_levels_and_materials() {
    for model in &LIBRARY {
        let from: Vec<(f32, BTreeSet<String>)> = source(model.path)
            .lods
            .iter()
            .map(|lod| {
                let materials = lod.faces.iter().map(|f| f.material.to_lowercase());
                (
                    lod.resolution,
                    materials.filter(|m| !m.is_empty()).collect(),
                )
            })
            .collect();
        let to: Vec<(f32, BTreeSet<String>)> = built(model.path)
            .lods
            .iter()
            .map(|lod| {
                let materials = lod.materials.iter().map(|m| m.name.to_lowercase());
                (
                    lod.resolution,
                    materials.filter(|m| !m.is_empty()).collect(),
                )
            })
            .collect();
        let sorted = |mut levels: Vec<(f32, BTreeSet<String>)>| {
            levels.sort_by(|a, b| a.0.total_cmp(&b.0));
            levels
        };
        assert_eq!(sorted(from), sorted(to), "{}", model.path);
    }
}

#[test]
fn every_texture_and_material_is_shipped_or_a_known_game_path() {
    let mut named = BTreeSet::new();
    for model in &LIBRARY {
        for lod in built(model.path).lods {
            named.extend(lod.textures);
            named.extend(lod.proxies);
            for material in lod.materials {
                named.insert(material.name);
                named.extend(material.stages.into_iter().map(|s| s.texture));
            }
        }
    }
    for (name, bytes) in LIBRARY_FILES {
        if has_extension(name, "rvmat") {
            let rvmat = Rvmat::read(&mut Cursor::new(bytes)).unwrap();
            named.extend(rvmat.stages.into_iter().map(|s| s.texture));
            // the surface is no stage: take every quoted path of the text as well
            let text = std::str::from_utf8(bytes).unwrap();
            let quoted = text.split('"').skip(1).step_by(2);
            named.extend(quoted.filter(|q| q.contains('\\')).map(str::to_owned));
        }
    }
    let prefix = format!("{LIBRARY_PREFIX}\\");
    for name in named {
        let name = name.to_lowercase();
        let known = name.is_empty()
            || name.starts_with("#(")
            || GAME_FILES.contains(&name.as_str())
            || name.strip_prefix(&prefix).is_some_and(|below| {
                let below = below.replace('\\', "/");
                LIBRARY_FILES.iter().any(|(own, _)| *own == below)
            });
        assert!(known, "{name} is neither shipped nor a known game file");
    }
}

#[test]
fn the_levels_stay_within_their_limits() {
    for model in &LIBRARY {
        let p3d = source(model.path);
        for (resolution, limit) in LEVELS {
            let lod = p3d
                .lods
                .iter()
                .find(|l| l.resolution.total_cmp(&resolution).is_eq())
                .unwrap();
            let triangles: usize = lod.faces.iter().map(|f| f.vertices.len() - 2).sum();
            assert!(
                (1..=limit).contains(&triangles),
                "{}: level {resolution} has {triangles} triangles",
                model.path
            );
        }
    }
}

#[test]
fn the_sources_pass_the_model_check() {
    // the codes of the warnings that are expected; `models/README.md` says there are none
    let expected: [&str; 0] = [];
    for model in &LIBRARY {
        for finding in source(model.path).check(&CheckOptions::new()) {
            let fine = match finding.severity {
                Severity::Note => true,
                Severity::Warning => expected.contains(&finding.code),
                _ => false,
            };
            assert!(fine, "{}: {finding}", model.path);
        }
    }
}

#[test]
fn the_library_is_smaller_than_15_mb() {
    let size: usize = LIBRARY_FILES.iter().map(|(_, bytes)| bytes.len()).sum();
    assert!(size < 15_000_000, "{size} bytes");
}

#[test]
fn write_library_writes_every_file() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("naves/plants");
    // twice: a second build writes over the files of the first
    for _ in 0..2 {
        write_library(&dest).unwrap();
        for (name, bytes) in LIBRARY_FILES {
            assert!(std::fs::read(dest.join(name)).unwrap() == *bytes, "{name}");
        }
        let at_top = std::fs::read_dir(&dest).unwrap().count();
        let below = std::fs::read_dir(dest.join("pinus_mugo")).unwrap().count();
        assert_eq!(at_top + below - 1, LIBRARY_FILES.len());
    }
}
