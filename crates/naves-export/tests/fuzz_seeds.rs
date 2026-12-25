// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The seeds of the fuzz targets of this crate run as ordinary tests.

use std::path::PathBuf;

use naves_core::imagery::catalog::catalog;
use naves_export::building_catalog::parse_tags;
use naves_export::building_catalog::shape::{meshes, shape_of};
use naves_export::imagery_fetch::search_scene_count;
use naves_export::staged_models::bounding_centre;

include!("../../../fuzz/case/fit_cache_read.rs");
include!("../../../fuzz/case/loot_proto.rs");

#[test]
fn loot_proto_seeds() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/loot_proto");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let found = loot_proto_case::run(&std::fs::read(&path).unwrap());
        match name.as_str() {
            "valid" => assert_eq!(found, Some(2)),
            _ => assert_eq!(found, None, "seed {name}"),
        }
        seen += 1;
    }
    assert!(seen >= 4, "seeds in {}", dir.display());
}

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
fn fit_cache_read_seeds() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/fit_cache_read");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let read = fit_cache_read_case::run(&bytes);
        assert_eq!(read, Some(name == "valid"), "seed {name}");
        seen += 1;
    }
    assert!(seen >= 7, "seeds in {}", dir.display());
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
            // a strip that the file leaves out (offset and byte count 0) is no data, not a row of zeros
            "absent_strip" => {
                let why = result.unwrap_err();
                assert!(why.starts_with("not a GeoTIFF this can read"), "{why}");
            }
            _ => assert!(result.is_err(), "seed {name}"),
        }
        seen += 1;
    }
    assert!(seen >= 5, "seeds in {}", dir.display());
}

#[test]
fn eu_tree_cover_seeds() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/eu_tree_cover");
    let asked = naves_core::landcover::GeoWindow {
        south: 47.0,
        west: 12.0,
        north: 47.32,
        east: 12.32,
    };
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let result = naves_export::treecover_fetch::eu::read_picture(&bytes, asked, (32, 32));
        match name.as_str() {
            "valid" => assert_eq!(result.unwrap().len(), 32 * 32),
            // the north-east tile is not in the file
            "left_out_tiles" => {
                let pixels = result.unwrap();
                assert_eq!((pixels[0], pixels[31]), (7, 0));
            }
            _ => assert!(result.is_err(), "seed {name}"),
        }
        seen += 1;
    }
    assert!(seen >= 3, "seeds in {}", dir.display());
}

#[test]
fn model_centre_seeds() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/model_centre");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let result = bounding_centre(&std::fs::read(&path).unwrap());
        assert_eq!(
            result.is_ok(),
            name.ends_with("valid"),
            "seed {name}: {result:?}"
        );
        seen += 1;
    }
    assert!(seen >= 4, "seeds in {}", dir.display());
}

#[test]
fn building_shape_seeds() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/building_shape");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let result = meshes(&std::fs::read(&path).unwrap());
        assert_eq!(result.is_ok(), name.ends_with("valid"), "seed {name}");
        if let Ok(Some(meshes)) = result {
            assert!(shape_of(&meshes).is_some(), "seed {name}");
        }
        seen += 1;
    }
    assert!(seen >= 3, "seeds in {}", dir.display());
}

#[test]
fn building_tags_parse_seeds() {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/building_tags_parse");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let result = parse_tags(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(
            result.is_ok(),
            name.ends_with("valid"),
            "seed {name}: {result:?}"
        );
        seen += 1;
    }
    assert!(seen >= 4, "seeds in {}", dir.display());
}
