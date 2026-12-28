// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Runs the fuzz seed corpora as ordinary tests: every seed must give `Ok` or `Err`, never a panic.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helper code; failing loudly is the point"
)]

use std::path::PathBuf;

use naves_core::catalog::PieceCatalog;
use naves_core::dem::DemTile;
use naves_core::landcover::{GeoWindow, LandCover};
use naves_core::prefs::Preferences;
use naves_core::project::Project;

include!("../../../fuzz/case/reroute_search.rs");
include!("../../../fuzz/case/road_line.rs");
include!("../../../fuzz/case/rail_input.rs");
include!("../../../fuzz/case/osm_copy_roundtrip.rs");
include!("../../../fuzz/case/osm_select.rs");

fn seeds(target: &str) -> Vec<(String, Vec<u8>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/corpus")
        .join(target);
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no seeds in {}", dir.display());
    files
        .iter()
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(p).unwrap())
        })
        .collect()
}

#[test]
fn dem_tile_seeds() {
    for (name, data) in seeds("dem_tile") {
        let tile = DemTile::from_reader(std::io::Cursor::new(data));
        assert!(tile.is_ok(), "seed {name}: {:?}", tile.err());
    }
}

#[test]
fn prefs_parse_seeds() {
    for (name, data) in seeds("prefs_parse") {
        let result = Preferences::parse(&String::from_utf8_lossy(&data));
        assert_eq!(
            result.is_ok(),
            !matches!(name.as_str(), "damaged" | "wrong_type"),
            "seed {name}"
        );
    }
}

#[test]
fn project_parse_seeds() {
    for (name, data) in seeds("project_parse") {
        let result = Project::parse(&String::from_utf8_lossy(&data));
        assert_eq!(
            result.is_ok(),
            name.starts_with("roundtrip") || name == "mods",
            "seed {name}"
        );
    }
}

#[test]
fn mcp_project_set_seeds() {
    for (name, data) in seeds("mcp_project_set") {
        let request: serde_json::Value = serde_json::from_slice(&data).unwrap();
        let path = request["path"].as_str().unwrap();
        let result =
            Project::new("Seed", 47.0, 12.0, 4000.0).with_value(path, request["value"].clone());
        assert_eq!(
            result.is_ok(),
            name == "valid" || name == "list",
            "seed {name}: {result:?}"
        );
    }
}

#[test]
fn osm_read_seeds() {
    let window = GeoWindow {
        south: 47.54,
        west: 12.96,
        north: 47.61,
        east: 13.0,
    };
    let frame = naves_core::heightmap::MapGeo::new(&naves_core::project::Project::new(
        "Seeds", 47.595, 12.985, 2000.0,
    ))
    .unwrap();
    for (name, data) in seeds("osm_read") {
        let result = naves_core::osmdata::read_copy_from_bytes(&data)
            .map(|(data, _)| naves_core::osm::land_from(&data, window));
        assert_eq!(
            result.is_ok(),
            name == "valid" || name == "valid_lots",
            "seed {name}: {result:?}"
        );
        if let Ok(land) = result {
            let (areas, skipped) = naves_core::lot::areas(&land, &frame);
            assert_eq!(areas.len() + skipped, land.lots.len(), "seed {name}");
            if name == "valid_lots" {
                assert_eq!(areas.len(), 8, "six ways and two rings");
            }
        }
    }
}

#[test]
fn osm_ways_seeds() {
    let window = GeoWindow {
        south: 47.596,
        west: 12.978,
        north: 47.606,
        east: 12.992,
    };
    for (name, data) in seeds("osm_ways") {
        let result = naves_core::osmdata::read_copy_from_bytes(&data)
            .map(|(data, _)| naves_core::osm::ways_from(&data, window));
        assert_eq!(
            result.is_ok(),
            name.starts_with("valid"),
            "seed {name}: {result:?}"
        );
    }
}

#[test]
fn overrides_parse_seeds() {
    for (name, data) in seeds("overrides_parse") {
        let text = String::from_utf8(data).unwrap();
        let result = naves_core::objects::Overrides::parse(&text);
        assert_eq!(result.is_ok(), name == "valid", "seed {name}: {result:?}");
    }
}

#[test]
fn way_edits_parse_seeds() {
    for (name, data) in seeds("way_edits_parse") {
        let text = String::from_utf8(data).unwrap();
        let result = naves_core::edits::WayEdits::parse(&text);
        assert_eq!(result.is_ok(), name == "valid", "seed {name}: {result:?}");
    }
}

#[test]
fn terrain_edits_parse_seeds() {
    for (name, data) in seeds("terrain_edits_parse") {
        let text = String::from_utf8(data).unwrap();
        let result = naves_core::edits::TerrainEdits::parse(&text);
        assert_eq!(result.is_ok(), name == "valid", "seed {name}: {result:?}");
    }
}

#[test]
fn ground_edits_parse_seeds() {
    for (name, data) in seeds("ground_edits_parse") {
        let text = String::from_utf8(data).unwrap();
        let result = naves_core::edits::GroundEdits::parse(&text);
        assert_eq!(result.is_ok(), name == "valid", "seed {name}: {result:?}");
    }
}

#[test]
fn object_edits_parse_seeds() {
    for (name, data) in seeds("object_edits_parse") {
        let text = String::from_utf8(data).unwrap();
        let result = naves_core::edits::ObjectEdits::parse(&text);
        // `valid` is the file with one entry of each kind; `valid-*` those with one kind more
        assert_eq!(
            result.is_ok(),
            name.starts_with("valid"),
            "seed {name}: {result:?}"
        );
    }
}

#[test]
fn imagery_catalog_seeds() {
    for (name, data) in seeds("imagery_catalog") {
        let text = String::from_utf8(data).unwrap();
        let result = naves_core::imagery::catalog::parse_sources(&text);
        assert_eq!(result.is_ok(), name == "valid", "seed {name}");
    }
}

#[test]
fn imagery_tile_seeds() {
    let project = Project::new("Seed", 47.557, 12.974, 800.0);
    for (name, data) in seeds("imagery_tile") {
        let result = naves_core::imagery::ImageryRaster::from_bytes(data, &project, 2.0);
        assert_eq!(result.is_ok(), name == "valid", "seed {name}");
    }
}

#[test]
fn landcover_tile_seeds() {
    let window = GeoWindow {
        south: 47.54,
        west: 12.96,
        north: 47.56,
        east: 12.99,
    };
    for (name, data) in seeds("landcover_tile") {
        let result = LandCover::from_bytes(data, window);
        assert_eq!(result.is_ok(), name == "valid", "seed {name}");
    }
}

#[test]
fn odol_read_seeds_measure_as_bridge_parts() {
    // what the odol_read target does with a model that reads: never a panic
    for (_, data) in seeds("odol_read") {
        let Ok(model) = naves_formats::odol::read_odol(&data) else {
            continue;
        };
        let models: std::collections::BTreeMap<String, _> = [
            "dz\\structures\\roads\\bridges\\bridge_metal_25.p3d",
            "dz\\structures\\roads\\panels\\panel_concrete_1.p3d",
            "dz\\structures\\industrial\\misc\\misc_concretepipe.p3d",
        ]
        .into_iter()
        .map(|k| (k.to_string(), model.clone()))
        .collect();
        drop(PieceCatalog::from_models(&models));
    }
}

#[test]
fn smooth_line_seeds() {
    use naves_core::smooth::{Sample, SmoothParams, resample, smooth_line};
    for (name, data) in seeds("smooth_line") {
        let samples: Vec<Sample> = data
            .as_chunks::<17>()
            .0
            .iter()
            .map(|c| Sample {
                at: (
                    f64::from_le_bytes(c[0..8].try_into().unwrap()),
                    f64::from_le_bytes(c[8..16].try_into().unwrap()),
                ),
                fixed: c[16] & 1 != 0,
                stiffness: if c[16] & 2 != 0 { 10.0 } else { 1.0 },
            })
            .collect();
        let result = smooth_line(&samples, &SmoothParams::default());
        let good = matches!(name.as_str(), "corner" | "straight");
        assert_eq!(result.is_ok(), good, "seed {name}: {:?}", result.err());
        let line: Vec<(f64, f64)> = samples.iter().map(|s| s.at).collect();
        let _ = resample(&line, 2.0);
    }
}

#[test]
fn reroute_raster_seeds() {
    use naves_core::reroute::raster::{Clearance, Obstacles, chamfer, exempt_samples, samples};
    for (name, data) in seeds("reroute_raster") {
        let mut road = Vec::new();
        let mut original = Vec::new();
        let mut probes = Vec::new();
        for c in data.as_chunks::<17>().0 {
            let p = (
                f64::from_le_bytes(c[0..8].try_into().unwrap()),
                f64::from_le_bytes(c[8..16].try_into().unwrap()),
            );
            match c[16] {
                0 => road.push(p),
                1 => original.push(p),
                3 => probes.push(p),
                _ => {}
            }
        }
        let mut o = Obstacles::new((-50.0, -50.0), (250.0, 250.0), 4.0, 200.0, 3.0, 20_000);
        o.stamp_water(&|p| p.0 > 100.0 && p.0 < 120.0 && p.1 > 100.0 && p.1 < 120.0);
        let flags: Vec<bool> = samples(&road).iter().map(|p| p.0 < 100.0).collect();
        o.stamp_road(&road, 6.0, &flags);
        o.set_original(&original);
        o.finish();
        let clear = Clearance::new(5.0, 12.0).unwrap();
        for pair in probes.windows(2) {
            let blocked = o.segment(pair[0], pair[1], clear);
            if name == "scene" {
                assert!(
                    blocked.is_err(),
                    "seed {name}: a probe through the lake is free"
                );
                break;
            }
        }
        let _ = (samples(&road), exempt_samples(&road, &original, 20.0, 10.0));
        let _ = o.water_cap_m();
        let _ = chamfer(&[true, false, true], 3, 1, 2.0);
    }
}

#[test]
fn reroute_search_seeds() {
    let mut found = std::collections::BTreeMap::new();
    for (name, data) in seeds("reroute_search") {
        found.insert(name, reroute_search_case::run(&data));
    }
    // the plain legs have a route (twice: the search and the relaxed search, within the tiny budgets of the
    // target); the bad ones none and no panic
    for name in ["straight", "dead_ends"] {
        assert_eq!(found.get(name), Some(&2), "{name}: {found:?}");
    }
    for name in ["nan", "huge", "radius_zero", "same_anchor", "short"] {
        assert_eq!(found.get(name), Some(&0), "{name}: {found:?}");
    }
}

#[test]
fn road_line_seeds() {
    for (name, data) in seeds("road_line") {
        assert_eq!(
            road_line_case::run(&data),
            Some(name == "valid"),
            "seed {name}"
        );
    }
}

#[test]
fn osm_manifest_parse_seeds() {
    for (name, data) in seeds("osm_manifest_parse") {
        let result = naves_core::osmcopy::parse_manifest(
            &String::from_utf8_lossy(&data),
            std::path::Path::new("copy.toml"),
        );
        assert_eq!(result.is_ok(), name == "valid", "seed {name}: {result:?}");
        if let Ok(manifest) = result {
            let window = manifest.import[0].window;
            assert!(naves_core::osmcopy::covers(&manifest, window));
        }
    }
}

#[test]
fn osm_copy_roundtrip_seeds() {
    // valid and nodes_only are written and read back; id_overflow is refused by the writer; the
    // truncated and empty ones are not cases
    for (name, data) in seeds("osm_copy_roundtrip") {
        let expected = match name.as_str() {
            "valid" | "nodes_only" => Some(true),
            "id_overflow" => Some(false),
            _ => None,
        };
        assert_eq!(osm_copy_roundtrip_case::run(&data), expected, "seed {name}");
    }
}

#[test]
fn osm_copy_read_seeds() {
    for (name, data) in seeds("osm_copy_read") {
        let (data, _) = naves_core::osmdata::read_copy_from_bytes(&data)
            .unwrap_or_else(|e| panic!("seed {name}: {e}"));
        assert!(!data.nodes.is_empty(), "seed {name}");
    }
}

#[test]
fn mcp_token_line_seeds() {
    let token = naves_core::mcp_token::Token::from_hex(&"a".repeat(64)).unwrap();
    for (name, data) in seeds("mcp_token_line") {
        assert_eq!(token.matches_line(&data), name == "valid", "seed {name}");
    }
}

#[test]
fn editor_discovery_seeds() {
    for (name, data) in seeds("editor_discovery") {
        let parsed = naves_core::editor_discovery::parse(&data);
        // The seeds hold Unix paths, which are not absolute on Windows: there only "no panic" is checked.
        if cfg!(unix) {
            assert_eq!(parsed.is_ok(), name == "valid", "seed {name}: {parsed:?}");
        }
    }
}

#[test]
fn osm_select_seeds() {
    for (name, data) in seeds("osm_select") {
        let found = osm_select_case::run(&data);
        // the two fixtures hold something in the window; the truncated file is refused
        assert_eq!(found.is_some(), name != "truncated", "seed {name}");
        if let Some(nodes) = found {
            assert!(nodes > 0, "seed {name}: nothing selected");
        }
    }
}

#[test]
fn rail_input_seeds() {
    for (name, data) in seeds("rail_input") {
        // the lines of track and how many of them fitted (a fit that leaves gaps still fits: it reports them)
        let expected = match name.as_str() {
            "not-json" => None,
            // a standard-gauge and a narrow-gauge line
            "valid" => Some((2, 2)),
            "hairpin" => Some((1, 1)),
            // the three slow units of the 10 minute run of 2026-12-19 (61 s, 69 s and more than 120 s alone): a
            // line of 1 km and more is counted and not fitted (`MAX_FIT_LINE_M`), so the case stays quick
            "slow-a5774d75" => Some((3, 1)),
            "slow-c6270ffd" => Some((4, 0)),
            "slow-ce3d3929" => Some((4, 1)),
            // the slow unit of the 10 minute run of 2026-12-20: 11 s under the sanitizer at a machine load of 15, the beam
            // fit of lines of up to 1 km (then `MAX_FIT_LINE_M`); with the budget its lines are all counted
            "slow-3bf2ec62" => Some((5, 0)),
            // a trackbed only, a way without its nodes, a way off the map: no track to fit
            _ => Some((0, 0)),
        };
        assert_eq!(rail_input_case::run(&data), expected, "seed {name}");
    }
}

#[test]
fn fuzz_seeds_vegetation_tags() {
    for (name, data) in seeds("vegetation_tags") {
        let text = String::from_utf8(data).unwrap();
        let result = naves_core::vegetation::tags::read_tags(&text);
        // seeds are named by outcome; a file the fuzzer added only has to not panic
        if name.starts_with("valid") {
            assert!(result.is_ok(), "seed {name}");
        } else if name.starts_with("invalid") {
            assert!(result.is_err(), "seed {name}");
        }
    }
}
