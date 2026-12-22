// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The seeds of the fuzz targets of this crate run as ordinary tests.

use std::path::PathBuf;

use naves_core::imagery::catalog::catalog;
use naves_export::imagery_fetch::search_scene_count;

#[test]
fn stac_response_seeds() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/stac_response");
    let source = catalog(None)
        .unwrap()
        .into_iter()
        .find(|s| s.id == "sentinel2-scenes")
        .unwrap();
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let result = search_scene_count(&source, "visual", &std::fs::read(&path).unwrap());
        match name.as_str() {
            "valid" => assert_eq!(result.unwrap(), 2, "two scenes in the real answer"),
            _ => assert!(result.is_err(), "seed {name}"),
        }
        seen += 1;
    }
    assert!(seen >= 3, "seeds in {}", dir.display());
}

#[test]
fn dem_terrarium_seeds() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/dem_terrarium");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let result = naves_export::dem_fetch::terrarium(&std::fs::read(&path).unwrap());
        match name.as_str() {
            "valid" => assert_eq!(result.unwrap().len(), 512 * 512),
            _ => assert!(result.is_err(), "seed {name}"),
        }
        seen += 1;
    }
    assert!(seen >= 4, "seeds in {}", dir.display());
}

#[test]
fn weather_daily_json_seeds() {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/weather_daily_json");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let result = naves_export::weather_fetch::parse_daily(bytes.as_slice());
        if name.starts_with("valid") {
            let answer = result.unwrap();
            assert_eq!(answer.dates.first().copied(), Some((1991, 1, 1)));
            assert_eq!(answer.dates.len(), 3, "the days of the answer");
            assert_eq!(answer.columns.len(), 2, "its two columns");
            assert_eq!(
                answer.columns.get("temperature_2m_max").map(Vec::len),
                Some(3),
                "one value per day"
            );
        } else {
            // a cut-off answer
            assert!(result.is_err(), "seed {name}");
        }
        seen += 1;
    }
    assert!(seen >= 2, "seeds in {}", dir.display());
}

#[test]
fn osm_overpass_json_seeds() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/osm_overpass_json");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let result = naves_export::osm_fetch::osm_from_overpass_json(bytes.as_slice());
        match name.as_str() {
            "valid" => {
                let (data, skipped) = result.unwrap();
                assert_eq!(skipped, 0);
                assert_eq!(data.nodes.len(), 4);
            }
            "bad_elements" => {
                let (_, skipped) = result.unwrap();
                assert_eq!(skipped, 6, "the elements that cannot be used");
            }
            // a cut-off answer and one with a remark of the server, which says the data is incomplete
            _ => assert!(result.is_err(), "seed {name}"),
        }
        seen += 1;
    }
    assert!(seen >= 4, "seeds in {}", dir.display());
}

#[test]
fn hansen_tile_seeds() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/hansen_tile");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let result = naves_export::treecover_fetch::hansen::read_tile(
            std::io::Cursor::new(bytes),
            16,
            2..14,
            3..11,
        );
        match name.as_str() {
            "valid" => assert_eq!(result.unwrap().len(), 12 * 8),
            _ => assert!(result.is_err(), "seed {name}"),
        }
        seen += 1;
    }
    assert!(seen >= 4, "seeds in {}", dir.display());
}
