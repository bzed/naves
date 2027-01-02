// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Behaviour of the project file (`naves.toml`).

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::climate::Climate;
use naves_core::ident::world_ident;
use naves_core::modref::{CannotAdd, why_not_add};
use naves_core::project::{GroundSettings, HeightSolve, ModRef, Project, ProjectError, RockColour};
use naves_core::weather::{DEFAULT_MIN_TEMP_C, RealWeather, WeatherSettings};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn invalid_field(toml: &str, field: &str) {
    match Project::parse(toml) {
        Err(ProjectError::Invalid(msg)) => {
            assert!(msg.contains(field), "message {msg:?} does not name {field}");
        }
        other => panic!("expected Invalid({field}), got {other:?}"),
    }
}

/// A project file with the grid of 1024 (the tests below change single values of it).
fn base() -> String {
    let p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    assert_eq!(p.grid.terrain_size, 1024);
    toml::to_string(&p).unwrap()
}

/// A new project gets the finest grid the game client can show on its map: terrain cells of at least 4 m.
#[test]
fn a_new_project_has_the_finest_grid_the_game_shows() {
    for (real_m, size) in [
        (12800.0, 1024),
        (16384.0, 2048),
        (25600.0, 2048),
        (65536.0, 8192),
        (4000.0, 256),
        (1000.0, 256),
    ] {
        let p = Project::new("x", 47.585, 12.965, real_m);
        assert_eq!(
            (p.grid.terrain_size, p.grid.land_size),
            (size, size / 8),
            "{real_m} m"
        );
    }
    assert!(
        Project::new("x", 47.585, 12.965, 12800.0)
            .check_game_grid()
            .is_ok()
    );
}

#[test]
fn a_project_file_that_names_1024_keeps_it() {
    let p = Project::parse(&base()).unwrap();
    assert_eq!((p.grid.terrain_size, p.grid.land_size), (1024, 128));
}

/// `land_size` has no default in a project file: naming only the terrain size is a parse error that names
/// the missing field, never a pairing of 1024 with a default land size.
#[test]
fn a_project_file_that_names_only_the_terrain_size_is_a_clear_error() {
    let t = base().replace("land_size = 128\n", "");
    assert!(!t.contains("land_size"));
    match Project::parse(&t) {
        Err(e) => assert!(e.to_string().contains("land_size"), "{e}"),
        Ok(p) => assert_eq!(p.grid.land_size * 8, p.grid.terrain_size),
    }
}

#[test]
fn ident_is_ascii() {
    assert_eq!(world_ident("Náves"), "naves");
    assert_eq!(world_ident("Königssee Test"), "konigssee_test");
    assert_eq!(world_ident("3 Gipfel"), "w3_gipfel");
    assert_eq!(world_ident(""), "w");
    assert_eq!(world_ident("  --  "), "w");
}

#[test]
fn ascii_name_keeps_the_look_of_the_name() {
    use naves_core::ident::ascii_name;
    assert_eq!(ascii_name("Königssee \"Test\""), "Konigssee Test");
    assert_eq!(ascii_name("Náves"), "Naves");
    assert_eq!(ascii_name("  a\tb  "), "a b");
    assert_eq!(ascii_name("日本"), "");
}

#[test]
fn roundtrip_toml() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    p.sources.dem = vec!["dem/a.tif".into(), "dem/b.tif".into()];
    p.save(dir.path()).unwrap();
    assert_eq!(Project::load(dir.path()).unwrap(), p);
}

#[test]
fn save_leaves_only_the_project_file() {
    let dir = tempfile::tempdir().unwrap();
    Project::new("x", 0.0, 0.0, 1000.0)
        .save(dir.path())
        .unwrap();
    Project::new("y", 0.0, 0.0, 1000.0)
        .save(dir.path())
        .unwrap();
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from("naves.toml")]);
    assert_eq!(Project::load(dir.path()).unwrap().name, "y");
}

#[test]
fn new_uses_documented_defaults() {
    let p = Project::new("Königssee Test", 1.0, 2.0, 4000.0);
    assert_eq!(p.world, "konigssee_test");
    assert!(close(p.scale.horizontal, 0.5) && close(p.scale.height, 0.5));
    assert_eq!((p.grid.terrain_size, p.grid.land_size), (256, 32));
    assert_eq!(p.sources.dem, [] as [std::path::PathBuf; 0]);
}

#[test]
fn derived_sizes() {
    let p = Project::new("x", 0.0, 0.0, 12800.0);
    assert!(close(p.map_size_m(), 6400.0));
    assert!(close(p.terrain_cell_m(), 6.25));
}

#[test]
fn rejects_bad_grid() {
    let t = base().replace("terrain_size = 1024", "terrain_size = 1000");
    invalid_field(&t, "terrain_size");
    let t = base().replace("terrain_size = 1024", "terrain_size = 128");
    invalid_field(&t, "terrain_size");
    let t = base().replace("terrain_size = 1024", "terrain_size = 16384");
    invalid_field(&t, "terrain_size");
    let t = base().replace("land_size = 128", "land_size = 300");
    invalid_field(&t, "land_size");
}

/// The game client needs 8 terrain cells per land cell (as Livonia and Chernarus have): with fewer it
/// overflows a fixed 128-height buffer when it builds the land segments and crashes.
#[test]
fn land_grid_must_be_an_eighth_of_the_terrain_grid() {
    for (terrain, land) in [(256, 32), (1024, 128), (8192, 1024)] {
        let t = base()
            .replace("terrain_size = 1024", &format!("terrain_size = {terrain}"))
            .replace("land_size = 128", &format!("land_size = {land}"));
        let p = Project::parse(&t).unwrap();
        assert_eq!((p.grid.terrain_size, p.grid.land_size), (terrain, land));
    }
    for land in [256, 64, 1024] {
        let t = base().replace("land_size = 128", &format!("land_size = {land}"));
        match Project::parse(&t) {
            Err(ProjectError::Invalid(msg)) => {
                assert!(msg.contains("land_size"), "{msg}");
                assert!(msg.contains("terrain_size / 8"), "{msg}");
                assert!(
                    msg.contains("128"),
                    "the message suggests the right value: {msg}"
                );
            }
            other => panic!("land_size = {land}: expected Invalid, got {other:?}"),
        }
    }
}

#[test]
fn rejects_bad_scale() {
    invalid_field(
        &base().replace("horizontal = 0.5", "horizontal = 3.0"),
        "horizontal",
    );
    invalid_field(
        &base().replace("horizontal = 0.5", "horizontal = 0.0"),
        "horizontal",
    );
    invalid_field(
        &base().replace("horizontal = 0.5", "horizontal = nan"),
        "horizontal",
    );
    invalid_field(&base().replace("height = 0.5", "height = 2.5"), "height");
}

#[test]
fn rejects_bad_world_name() {
    invalid_field(
        &base().replace("world = \"berchtesgaden\"", "world = \"Náves\""),
        "world",
    );
    invalid_field(
        &base().replace("world = \"berchtesgaden\"", "world = \"1abc\""),
        "world",
    );
    invalid_field(
        &base().replace("world = \"berchtesgaden\"", "world = \"\""),
        "world",
    );
}

#[test]
fn rejects_bad_area() {
    invalid_field(
        &base().replace("center_lat = 47.585", "center_lat = 91.0"),
        "center_lat",
    );
    invalid_field(
        &base().replace("center_lon = 12.965", "center_lon = 181.0"),
        "center_lon",
    );
    invalid_field(
        &base().replace("real_extent_m = 12800.0", "real_extent_m = 0.0"),
        "real_extent_m",
    );
}

#[test]
fn rejects_absolute_or_escaping_dem_paths() {
    let t = base().replace("dem = []", "dem = [\"/etc/passwd\"]");
    invalid_field(&t, "sources.dem");
    let t = base().replace("dem = []", "dem = [\"../x.tif\"]");
    invalid_field(&t, "sources.dem");
}

#[test]
fn garbage_is_a_parse_error() {
    assert!(matches!(
        Project::parse("this is not toml ="),
        Err(ProjectError::Parse(_))
    ));
    assert!(matches!(Project::parse(""), Err(ProjectError::Parse(_))));
}

#[test]
fn load_reports_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        Project::load(dir.path()),
        Err(ProjectError::Io { .. })
    ));
}

#[test]
fn with_value_sets_a_nested_field() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    let q = p
        .with_value("scale.height", serde_json::json!(0.75))
        .unwrap();
    assert!(close(q.scale.height, 0.75));
    assert!(close(p.scale.height, 0.5), "the original is unchanged");
    let q = p
        .with_value("sources.dem", serde_json::json!(["dem/a.tif"]))
        .unwrap();
    assert_eq!(q.sources.dem, vec![std::path::PathBuf::from("dem/a.tif")]);
    let q = p.with_value("name", serde_json::json!("Other")).unwrap();
    assert_eq!(q.name, "Other");
}

#[test]
fn with_value_validates_like_parse() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    let err = p
        .with_value("scale.horizontal", serde_json::json!(3))
        .unwrap_err();
    assert!(err.to_string().contains("horizontal"), "{err}");
    let err = p
        .with_value("grid.terrain_size", serde_json::json!(1000))
        .unwrap_err();
    assert!(err.to_string().contains("terrain_size"), "{err}");
    let err = p
        .with_value("sources.dem", serde_json::json!(["/etc/passwd"]))
        .unwrap_err();
    assert!(err.to_string().contains("sources.dem"), "{err}");
}

#[test]
fn with_value_rejects_unknown_paths_and_wrong_types() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    for (path, value) in [
        ("", serde_json::json!(1)),
        ("nope", serde_json::json!(1)),
        ("scale.nope", serde_json::json!(1)),
        ("scale.height.deeper", serde_json::json!(1)),
        ("scale..height", serde_json::json!(1)),
        ("scale.height", serde_json::json!("high")),
        ("scale", serde_json::json!(5)),
        ("scale.height", serde_json::Value::Null),
    ] {
        assert!(
            matches!(
                p.with_value(path, value.clone()),
                Err(ProjectError::Invalid(_))
            ),
            "{path} = {value}"
        );
    }
}

#[test]
fn setting_the_terrain_grid_sets_the_land_grid() {
    let p = Project::new("x", 0.0, 0.0, 12800.0);
    let q = p
        .with_value("grid.terrain_size", serde_json::json!(2048))
        .unwrap();
    assert_eq!((q.grid.terrain_size, q.grid.land_size), (2048, 256));
    // the land grid alone can only be set to the one value that fits
    let err = p
        .with_value("grid.land_size", serde_json::json!(256))
        .unwrap_err();
    assert!(err.to_string().contains("terrain_size / 8"), "{err}");
}

#[test]
fn a_project_without_the_new_settings_loads_and_writes_as_before() {
    // a file of before the ground classes: no climate, no `[ground]` table, and neither appears when it is saved
    let p = Project::parse(&base()).unwrap();
    assert_eq!(p.climate, Climate::Temperate, "the default climate");
    assert_eq!(p.ground, GroundSettings::default());
    let text = toml::to_string(&p).unwrap();
    assert!(!text.contains("climate"), "{text}");
    assert!(!text.contains("[ground]"), "{text}");
    assert_eq!(text, base(), "a project file of before saves unchanged");
}

#[test]
fn the_climate_and_the_ground_lines_round_trip() {
    let mut p = Project::new("x", 47.0, 12.0, 4000.0);
    p.climate = Climate::Cold;
    p.ground.snow_line_m = Some(900.0);
    p.ground.grass_line_m = 1500.0;
    let text = toml::to_string(&p).unwrap();
    assert!(text.contains("climate = \"cold\""), "{text}");
    assert!(text.contains("[ground]"), "{text}");
    assert!(text.contains("snow_line_m = 900.0"), "{text}");
    assert!(text.contains("grass_line_m = 1500.0"), "{text}");
    assert_eq!(Project::parse(&text).unwrap(), p);
    // the snow line alone may be left to the climate
    p.ground.snow_line_m = None;
    let text = toml::to_string(&p).unwrap();
    assert!(!text.contains("snow_line_m"), "{text}");
    let back = Project::parse(&text).unwrap();
    assert_eq!(back.ground.snow_line_m, None);
    assert!((back.ground.snow_line(Climate::Cold) - 1200.0).abs() < 1e-9);
}

#[test]
fn an_unknown_climate_is_a_project_file_error() {
    let text = base().replacen(
        "world = \"berchtesgaden\"",
        "world = \"berchtesgaden\"\nclimate = \"arctic\"",
        1,
    );
    match Project::parse(&text) {
        Err(ProjectError::Parse(e)) => {
            let message = e.to_string();
            assert!(message.contains("climate"), "{message}");
        }
        other => panic!("expected a parse error, got {other:?}"),
    }
}

#[test]
fn the_default_snow_line_follows_the_climate() {
    let ground = GroundSettings::default();
    assert!((ground.snow_line(Climate::Temperate) - 2900.0).abs() < 1e-9);
    assert!((ground.snow_line(Climate::Cold) - 1200.0).abs() < 1e-9);
    assert!((ground.snow_line(Climate::Dry) - 4500.0).abs() < 1e-9);
}

#[test]
fn with_value_sets_the_climate_and_the_ground_lines() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    let q = p.with_value("climate", serde_json::json!("dry")).unwrap();
    assert_eq!(q.climate, Climate::Dry);
    let q = p
        .with_value("ground.grass_line_m", serde_json::json!(1700.0))
        .unwrap();
    assert!(close(q.ground.grass_line_m, 1700.0));
    let q = p
        .with_value("ground.snow_line_m", serde_json::json!(3200.0))
        .unwrap();
    assert_eq!(q.ground.snow_line_m, Some(3200.0));
    let err = p
        .with_value("climate", serde_json::json!("arctic"))
        .unwrap_err();
    assert!(err.to_string().contains("climate"), "{err}");
    let err = p
        .with_value("ground.grass_line_m", serde_json::json!(-5.0))
        .unwrap_err();
    assert!(err.to_string().contains("grass_line_m"), "{err}");
}

/// The project file of [`base`] with a `[ground]` table holding `edge_m = <edge>`.
fn with_ground_edge(edge: &str) -> String {
    format!("{}\n[ground]\nedge_m = {edge}\n", base())
}

#[test]
fn ground_edge_default_is_8() {
    let p = Project::parse(&base()).unwrap();
    assert!(close(p.ground.edge_m, 8.0), "{}", p.ground.edge_m);
    assert!(close(GroundSettings::default().edge_m, 8.0));
    assert!(close(p.ground.edge_m, naves_core::project::DEFAULT_EDGE_M));
    // the default does not appear in the file: a project without `[ground]` saves as before
    assert!(!toml::to_string(&p).unwrap().contains("edge_m"));
}

#[test]
fn ground_edge_reads_value() {
    // 0 is a hard edge, not the default
    let p = Project::parse(&with_ground_edge("0.0")).unwrap();
    assert!(close(p.ground.edge_m, 0.0), "{}", p.ground.edge_m);
    // a value is kept as it is; the build rounds it to the steps of the grid
    let p = Project::parse(&with_ground_edge("2.5")).unwrap();
    assert!(close(p.ground.edge_m, 2.5), "{}", p.ground.edge_m);
    let text = toml::to_string(&p).unwrap();
    assert!(text.contains("edge_m = 2.5"), "{text}");
    assert_eq!(Project::parse(&text).unwrap(), p);
    // the end of the range is taken
    let p = Project::parse(&with_ground_edge("32.0")).unwrap();
    assert!(close(p.ground.edge_m, 32.0), "{}", p.ground.edge_m);
}

#[test]
fn ground_edge_out_of_range_is_rejected() {
    for edge in ["-1.0", "32.5", "nan"] {
        invalid_field(&with_ground_edge(edge), "ground.edge_m");
    }
}

#[test]
fn project_set_ground_edge_without_ground_table() {
    // `base` has no `[ground]` table; `project_set` can still set a field of it
    let p = Project::parse(&base()).unwrap();
    assert!(!base().contains("[ground]"));
    let q = p
        .with_value("ground.edge_m", serde_json::json!(2.0))
        .unwrap();
    assert!(close(q.ground.edge_m, 2.0), "{}", q.ground.edge_m);
    assert!(
        close(
            q.ground.grass_line_m,
            naves_core::project::DEFAULT_GRASS_LINE_M
        ),
        "{}",
        q.ground.grass_line_m
    );
}

#[cfg(unix)]
#[test]
fn saving_keeps_the_file_mode_and_a_new_file_is_readable() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("naves.toml");
    let mode = |f: &std::path::Path| std::fs::metadata(f).unwrap().permissions().mode() & 0o777;
    let p = Project::new("x", 0.0, 0.0, 12800.0);
    p.save(dir.path()).unwrap();
    assert_eq!(mode(&file), 0o644, "a new project file is not private");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    p.save(dir.path()).unwrap();
    assert_eq!(mode(&file), 0o640, "saving keeps what the user set");
}

#[test]
fn old_project_files_still_load() {
    let seed = include_str!("../../../fuzz/corpus/project_parse/roundtrip");
    let p = Project::parse(seed).unwrap();
    assert!(p.sources.land_cover.is_empty() && p.sources.osm.is_empty());
    let saved = toml::to_string(&p).unwrap();
    assert!(
        !saved.contains("land_cover") && !saved.contains("osm"),
        "{saved}"
    );
}

#[test]
fn land_cover_and_osm_paths_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    p.sources.land_cover = vec!["landcover/a.tif".into()];
    p.sources.osm = vec!["osm/b.osm.pbf".into(), "osm/c.osm.pbf".into()];
    p.save(dir.path()).unwrap();
    assert_eq!(Project::load(dir.path()).unwrap(), p);
}

#[test]
fn rejects_absolute_or_escaping_land_cover_and_osm_paths() {
    let t = base().replace("[sources]", "[sources]\nland_cover = [\"/etc/passwd\"]");
    invalid_field(&t, "sources.land_cover");
    let t = base().replace("[sources]", "[sources]\nosm = [\"../x.pbf\"]");
    invalid_field(&t, "sources.osm");
}

fn with_imagery(extra: &str) -> String {
    format!(
        "{}\n[[sources.imagery]]\npath = \"imagery/a.tif\"\nattribution = \"Contains modified Copernicus Sentinel data 2025\"\nlicence = \"Copernicus Sentinel data, free and open\"\n{extra}",
        base()
    )
}

#[test]
fn old_project_has_no_imagery() {
    let p = Project::parse(&base()).unwrap();
    assert_eq!(
        p.sources.imagery,
        [] as [naves_core::project::ImageryFile; 0]
    );
    let saved = toml::to_string(&p).unwrap();
    assert!(
        !saved.contains("imagery"),
        "saving must not add the keys:\n{saved}"
    );
}

#[test]
fn imagery_round_trips() {
    use naves_core::project::ImageryFile;
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    p.sources.imagery = vec![
        ImageryFile {
            path: "imagery/a.tif".into(),
            attribution: "Contains modified Copernicus Sentinel data 2025".into(),
            licence: "Copernicus Sentinel data, free and open".into(),
            non_commercial: false,
        },
        ImageryFile {
            path: "imagery/b.tif".into(),
            attribution: "EOxCloudless".into(),
            licence: "CC BY-NC-SA 4.0".into(),
            non_commercial: true,
        },
    ];
    p.imagery.brightness = 1.25;
    p.save(dir.path()).unwrap();
    assert_eq!(Project::load(dir.path()).unwrap(), p);
}

#[test]
fn imagery_paths_stay_inside_the_project() {
    for bad in ["/etc/x.tif", "../x.tif", ""] {
        let t = with_imagery("").replace("imagery/a.tif", bad);
        invalid_field(&t, "sources.imagery");
    }
    assert!(Project::parse(&with_imagery("")).is_ok());
}

#[test]
fn attribution_and_licence_are_required() {
    let t = with_imagery("").replace(
        "attribution = \"Contains modified Copernicus Sentinel data 2025\"",
        "attribution = \"\"",
    );
    invalid_field(&t, "attribution");
    let t = with_imagery("").replace(
        "licence = \"Copernicus Sentinel data, free and open\"",
        "licence = \" \"",
    );
    invalid_field(&t, "licence");
}

#[test]
fn attribution_is_one_short_line() {
    let t = with_imagery("").replace("Sentinel data 2025", "Sentinel\\ndata 2025");
    invalid_field(&t, "attribution");
    let long = "x".repeat(501);
    let t = with_imagery("").replace("Sentinel data 2025", &long);
    invalid_field(&t, "attribution");
    let ok = "x".repeat(470);
    let t = with_imagery("").replace("Sentinel data 2025", &ok);
    assert!(Project::parse(&t).is_ok());
}

#[test]
fn nc_licence_must_be_marked() {
    let nc = with_imagery("").replace("Copernicus Sentinel data, free and open", "CC BY-NC-SA 4.0");
    invalid_field(&nc, "non_commercial");
    let marked = format!("{nc}non_commercial = true\n");
    assert!(Project::parse(&marked).is_ok());
    // "Licence" and "Sync" contain the letters but not the token
    let t = with_imagery("").replace(
        "Copernicus Sentinel data, free and open",
        "Licence NCA Sync",
    );
    assert!(Project::parse(&t).is_ok());
    let lower = with_imagery("").replace("Copernicus Sentinel data, free and open", "cc by-nc 4.0");
    invalid_field(&lower, "non_commercial");
}

#[test]
fn brightness_range() {
    let mut p = Project::new("x", 47.0, 12.0, 4000.0);
    for ok in [0.25, 1.0, 4.0] {
        p.imagery.brightness = ok;
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
    }
    for bad in [0.0, 0.24, 4.01, f64::NAN, f64::INFINITY] {
        p.imagery.brightness = bad;
        let dir = tempfile::tempdir().unwrap();
        let err = p.save(dir.path()).unwrap_err();
        assert!(err.to_string().contains("imagery.brightness"), "{err}");
    }
}

#[test]
fn imagery_is_brighter_by_default_and_a_project_keeps_its_own_value() {
    // satellite images are dark for a terrain (docs/research/2026-11-05-reference-terrains.md)
    let default = Project::parse(&base()).unwrap();
    assert!((default.imagery.brightness - 1.3).abs() < 1e-9);
    let own = Project::parse(&format!("{}\n[imagery]\nbrightness = 1.0\n", base())).unwrap();
    assert!((own.imagery.brightness - 1.0).abs() < 1e-9);
    // saved and loaded again, the project's own value is still there
    let again = Project::parse(&toml::to_string(&own).unwrap()).unwrap();
    assert!((again.imagery.brightness - 1.0).abs() < 1e-9);
}

#[test]
fn unknown_options_are_rejected_and_named() {
    // a typo, or an option of a newer Náves: reading it and saving the file again would drop it silently
    for (text, name) in [
        (format!("colour = 1\n{}", base()), "colour"),
        (base().replace("[area]", "[area]\ncolor = 1"), "color"),
        (
            base().replace("[scale]", "[scale]\nvertical = 0.5"),
            "vertical",
        ),
        (
            base().replace("[grid]", "[grid]\ntile_size = 8"),
            "tile_size",
        ),
        (
            base().replace("[sources]", "[sources]\nroads = []"),
            "roads",
        ),
        (
            format!("{}\n[imagery]\nbrightnes = 1.0\n", base()),
            "brightnes",
        ),
        (
            format!(
                "{}\n[[sources.imagery]]\npath = \"a.tif\"\nattribution = \"A\"\nlicence = \"CC BY 4.0\"\nlicense = \"x\"\n",
                base()
            ),
            "license",
        ),
    ] {
        match Project::parse(&text) {
            Err(ProjectError::Parse(e)) => {
                assert!(e.to_string().contains(name), "{name}: {e}");
                assert!(e.to_string().contains("unknown field"), "{name}: {e}");
            }
            other => panic!("{name}: expected a parse error, got {other:?}"),
        }
    }
    // the complete file is still accepted
    assert!(Project::parse(&with_imagery("")).is_ok());
}

#[test]
fn imagery_can_be_set_over_project_set() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    let q = p
        .with_value(
            "sources.imagery",
            serde_json::json!([{
                "path": "imagery/a.tif",
                "attribution": "A",
                "licence": "CC BY 4.0"
            }]),
        )
        .unwrap();
    assert_eq!(q.sources.imagery.len(), 1);
    assert!(!q.sources.imagery[0].non_commercial);
    let q = q
        .with_value("imagery.brightness", serde_json::json!(1.5))
        .unwrap();
    assert!((q.imagery.brightness - 1.5).abs() < 1e-9);
}

fn with_tree_cover(extra: &str) -> String {
    format!(
        "{}\n[[sources.tree_cover]]\npath = \"treecover/a.tif\"\nattribution = \"A\"\nlicence = \"CC BY 4.0\"\n{extra}",
        base()
    )
}

#[test]
fn tree_cover_files_round_trip() {
    use naves_core::project::TreeCoverFile;
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    p.sources.tree_cover = vec![
        TreeCoverFile {
            path: "treecover/a.tif".into(),
            attribution: "Copernicus".into(),
            licence: "free and open".into(),
            non_commercial: false,
            low_growth: true,
        },
        TreeCoverFile {
            path: "treecover/b.tif".into(),
            attribution: "B".into(),
            licence: "CC BY-NC 4.0".into(),
            non_commercial: true,
            low_growth: false,
        },
    ];
    p.save(dir.path()).unwrap();
    assert_eq!(Project::load(dir.path()).unwrap(), p);
    let q = Project::parse(&with_tree_cover("")).unwrap();
    assert!(!q.sources.tree_cover[0].low_growth);
    assert!(!q.sources.tree_cover[0].non_commercial);
}

#[test]
fn a_tree_cover_path_outside_the_project_is_refused() {
    for bad in ["/etc/x.tif", "../x.tif", ""] {
        let t = with_tree_cover("").replace("treecover/a.tif", bad);
        invalid_field(&t, "sources.tree_cover");
    }
    assert!(Project::parse(&with_tree_cover("")).is_ok());
}

#[test]
fn an_nc_licence_needs_non_commercial_for_tree_cover() {
    let nc = with_tree_cover("").replace("CC BY 4.0", "CC BY-NC 4.0");
    invalid_field(&nc, "sources.tree_cover non_commercial");
    assert!(Project::parse(&format!("{nc}non_commercial = true\n")).is_ok());
    let t = with_tree_cover("").replace("attribution = \"A\"", "attribution = \" \"");
    invalid_field(&t, "sources.tree_cover attribution");
}

#[test]
fn a_project_without_tree_cover_saves_as_before() {
    let p = Project::parse(&base()).unwrap();
    assert_eq!(
        p.sources.tree_cover,
        [] as [naves_core::project::TreeCoverFile; 0]
    );
    let saved = toml::to_string(&p).unwrap();
    assert!(!saved.contains("tree_cover"), "{saved}");
}

#[test]
fn tree_cover_can_be_set_over_project_set() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    let q = p
        .with_value(
            "sources.tree_cover",
            serde_json::json!([{"path": "a.tif", "attribution": "A", "licence": "CC BY 4.0"}]),
        )
        .unwrap();
    assert_eq!(q.sources.tree_cover.len(), 1);
}

fn with_grid(map_m: f64, terrain_size: u32) -> Project {
    let mut p = Project::new("x", 47.0, 12.0, map_m * 2.0);
    p.grid.terrain_size = terrain_size;
    p.grid.land_size = terrain_size / 8;
    p
}

fn game_grid_error(p: &Project) -> String {
    match p.check_game_grid() {
        Err(ProjectError::Invalid(msg)) => msg,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

/// The client crashes in worlds whose surface tiles (8 land cells, 64 terrain cells) are shorter than 256 m:
/// Livonia's grid (6.25 m terrain cells) and a 4 m grid load, 3.75 m and 3.125 m crash.
#[test]
fn the_game_grid_needs_terrain_cells_of_4_to_16_m() {
    for (map_m, size) in [
        (12800.0, 2048),
        (8192.0, 2048),
        (4096.0, 1024),
        (6400.0, 1024),
        (16384.0, 1024),
    ] {
        assert!(
            with_grid(map_m, size).check_game_grid().is_ok(),
            "{map_m} m at {size}"
        );
    }
    for (map_m, size) in [
        (6400.0, 2048),
        (3840.0, 1024),
        (3200.0, 1024),
        (16400.0, 1024),
    ] {
        game_grid_error(&with_grid(map_m, size));
    }
}

#[test]
fn the_game_grid_error_names_a_grid_that_works() {
    let msg = game_grid_error(&with_grid(6400.0, 2048));
    assert!(msg.contains("3.125"), "{msg}");
    assert!(msg.contains("terrain_size = 1024"), "{msg}");
    assert!(msg.contains("8192"), "{msg}");
    // a map too small for even the smallest grid says so
    let msg = game_grid_error(&with_grid(500.0, 256));
    assert!(msg.contains("1024"), "{msg}");
    // a map too large for the largest grid as well
    let msg = game_grid_error(&with_grid(200_000.0, 8192));
    assert!(msg.contains("131072"), "{msg}");
}

#[test]
fn an_old_project_file_reads_as_joints() {
    let p = Project::parse(&base()).unwrap();
    assert_eq!(p.roads.height_solve, HeightSolve::Joints);
    let saved = toml::to_string(&p).unwrap();
    assert!(
        !saved.contains("[roads]"),
        "saving must not add the section:\n{saved}"
    );
}

#[test]
fn height_solve_grid_round_trips() {
    let text = format!("{}\n[roads]\nheight_solve = \"grid\"\n", base());
    let p = Project::parse(&text).unwrap();
    assert_eq!(p.roads.height_solve, HeightSolve::Grid);
    let again = Project::parse(&toml::to_string(&p).unwrap()).unwrap();
    assert_eq!(again.roads.height_solve, HeightSolve::Grid);
    // the names the report uses
    assert_eq!(HeightSolve::Joints.as_str(), "joints");
    assert_eq!(HeightSolve::Grid.as_str(), "grid");
}

#[test]
fn an_unknown_height_solve_is_an_error() {
    let text = format!("{}\n[roads]\nheight_solve = \"mesh\"\n", base());
    match Project::parse(&text) {
        Err(ProjectError::Parse(e)) => {
            let message = e.to_string();
            assert!(message.contains("height_solve"), "{message}");
            assert!(message.contains("mesh"), "{message}");
        }
        other => panic!("expected a parse error, got {other:?}"),
    }
}

#[test]
fn height_solve_can_be_set_over_project_set() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    let q = p
        .with_value("roads.height_solve", serde_json::json!("grid"))
        .unwrap();
    assert_eq!(q.roads.height_solve, HeightSolve::Grid);
    match q.with_value("roads.height_solve", serde_json::json!("mesh")) {
        Err(ProjectError::Invalid(message)) => {
            assert!(message.contains("roads.height_solve"), "{message}");
        }
        other => panic!("expected an invalid-value error, got {other:?}"),
    }
}

/// A real weather table: a mild year around 600 m, every value in range.
fn a_weather_table() -> RealWeather {
    RealWeather {
        source: "Open-Meteo ERA5-Land, https://open-meteo.com/".to_string(),
        fetched_year: 2026,
        lat: 47.585,
        lon: 12.965,
        ref_elevation_m: 610.0,
        t_max_c: [
            2.0, 3.0, 7.0, 12.0, 17.0, 21.0, 23.0, 22.0, 18.0, 12.0, 6.0, 3.0,
        ],
        t_min_c: [
            -6.0, -5.0, -2.0, 2.0, 6.0, 10.0, 12.0, 11.0, 8.0, 3.0, -1.0, -5.0,
        ],
        wet_days: [
            0.4, 0.35, 0.4, 0.4, 0.45, 0.5, 0.5, 0.45, 0.4, 0.4, 0.4, 0.45,
        ],
        snow_share: [0.6, 0.5, 0.3, 0.05, 0.0, 0.0, 0.0, 0.0, 0.0, 0.02, 0.2, 0.5],
        cloud_cover: [
            0.7, 0.65, 0.6, 0.6, 0.6, 0.55, 0.5, 0.5, 0.55, 0.6, 0.7, 0.7,
        ],
        rel_humidity: [
            0.82, 0.79, 0.75, 0.72, 0.72, 0.73, 0.73, 0.75, 0.79, 0.81, 0.83, 0.83,
        ],
        wind_dir_deg: [
            255.0, 250.0, 240.0, 230.0, 225.0, 230.0, 240.0, 245.0, 250.0, 250.0, 255.0, 260.0,
        ],
        wind_speed_ms: [3.4, 3.5, 3.6, 3.4, 3.1, 3.0, 2.9, 2.8, 2.9, 3.0, 3.2, 3.4],
    }
}

/// A project file of before the weather has no `[weather]` section, and saving it adds none.
#[test]
fn project_without_weather_roundtrips() {
    let p = Project::parse(&base()).unwrap();
    assert!(p.weather.is_none());
    let dir = tempfile::tempdir().unwrap();
    p.save(dir.path()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("naves.toml")).unwrap();
    assert!(!text.contains("[weather"), "{text}");
    assert_eq!(Project::load(dir.path()).unwrap().weather, None);
}

/// `project_set` of any other field leaves the weather alone: an inserted default section would turn a map
/// that has no real weather into one that has, and change what the mission script does.
#[test]
fn with_value_keeps_weather_none() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    let q = p
        .with_value("scale.height", serde_json::json!(0.75))
        .unwrap();
    assert!(
        q.weather.is_none(),
        "scale.height added a [weather] section"
    );
    let q = p.with_value("name", serde_json::json!("Other")).unwrap();
    assert!(q.weather.is_none());
    let q = p
        .with_value("ground.grass_line_m", serde_json::json!(1700.0))
        .unwrap();
    assert!(q.weather.is_none());

    // a weather value can be set all the same, and the other limits get their defaults
    let q = p
        .with_value("weather.max_temp_c", serde_json::json!(30))
        .unwrap();
    let w = q.weather.unwrap();
    assert!(
        (w.min_temp_c - DEFAULT_MIN_TEMP_C).abs() < 1e-9,
        "{}",
        w.min_temp_c
    );
    assert!((w.max_temp_c - 30.0).abs() < 1e-9, "{}", w.max_temp_c);
    assert!(w.real.is_none());
}

#[test]
fn project_with_weather_roundtrips() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    p.weather = Some(WeatherSettings {
        min_temp_c: -25.0,
        max_temp_c: 35.0,
        real: Some(a_weather_table()),
    });
    p.save(dir.path()).unwrap();
    let back = Project::load(dir.path()).unwrap();
    assert_eq!(back, p);
    let text = std::fs::read_to_string(dir.path().join("naves.toml")).unwrap();
    assert!(text.contains("[weather]"), "{text}");
    assert!(text.contains("[weather.real]"), "{text}");
    assert!(text.contains("fetched_year = 2026"), "{text}");
    let table = back.weather.unwrap().real.unwrap();
    assert_eq!(table.source, a_weather_table().source);
    for (got, want) in table.t_max_c.iter().zip(a_weather_table().t_max_c) {
        assert!((got - want).abs() < 1e-9, "t_max_c: {got} != {want}");
    }
    for (got, want) in table
        .wind_dir_deg
        .iter()
        .zip(a_weather_table().wind_dir_deg)
    {
        assert!((got - want).abs() < 1e-9, "wind_dir_deg: {got} != {want}");
    }
}

#[test]
fn project_invalid_weather_fails_to_load() {
    let text = format!(
        "{}\n[weather]\nmin_temp_c = 10.0\nmax_temp_c = 5.0\n",
        base()
    );
    invalid_field(&text, "weather.");
    let text = format!(
        "{}\n[weather]\n[weather.real]\nsource = \"Open-Meteo\"\nfetched_year = 2026\nlat = 47.5\n\
         lon = 12.9\nref_elevation_m = 600.0\nwet_days = [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, \
         0.5, 1.4]\nt_max_c = [20.0, 20.0, 20.0, 20.0, 20.0, 20.0, 20.0, 20.0, 20.0, 20.0, 20.0, 20.0]\n\
         t_min_c = [5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0]\n\
         snow_share = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]\n\
         cloud_cover = [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5]\n\
         rel_humidity = [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5]\n\
         wind_dir_deg = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]\n\
         wind_speed_ms = [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0]\n",
        base()
    );
    invalid_field(&text, "wet_days");
}

#[test]
fn vegetation_settings_round_trip_and_default() {
    // A file without the section has the defaults.
    let mut p = Project::new("Berchtesgaden", 47.585, 12.965, 12800.0);
    assert_eq!((p.vegetation.seed, p.vegetation.density), (0, 1.0));
    let text = toml::to_string(&p).unwrap();
    assert!(
        text.contains("[vegetation]"),
        "a new project names its seed: {text}"
    );
    assert!(text.contains("seed = 0"));
    assert!(
        !text.contains("belt_pine_sink_m") && !text.contains("belt_pine_scale"),
        "the belt pine settings stay out of a default file: {text}"
    );
    let without: String = text.replace(
        "[vegetation]\nseed = 0\ndensity = 1.0\ndensity_variation = 0.5\n",
        "",
    );
    assert!(!without.contains("[vegetation]"));
    assert_eq!(Project::parse(&without).unwrap().vegetation, p.vegetation);

    p.vegetation.seed = 123_456_789_012;
    p.vegetation.density = 2.5;
    p.vegetation.belt_pine_sink_m = (0.2, 1.5);
    p.vegetation.belt_pine_scale = (0.7, 0.8);
    let dir = tempfile::tempdir().unwrap();
    p.save(dir.path()).unwrap();
    assert_eq!(Project::load(dir.path()).unwrap(), p);
}

#[test]
fn a_density_outside_0_to_4_is_refused() {
    let text = base();
    for bad in ["-0.1", "4.5", "nan"] {
        let t = text.replace("density = 1.0", &format!("density = {bad}"));
        invalid_field(&t, "vegetation.density");
    }
    for ok in ["0.0", "4.0"] {
        let t = text.replace("density = 1.0", &format!("density = {ok}"));
        assert!(Project::parse(&t).is_ok(), "density {ok}");
    }
}

#[test]
fn a_seed_the_file_cannot_hold_is_refused() {
    let p = Project::new("x", 0.0, 0.0, 12800.0);
    let refused = p.with_value("vegetation.seed", serde_json::json!(u64::MAX));
    assert!(matches!(refused, Err(ProjectError::Invalid(m)) if m.contains("vegetation.seed")));
    let kept = p
        .with_value("vegetation.seed", serde_json::json!(i64::MAX))
        .unwrap();
    assert_eq!(kept.vegetation.seed, u64::try_from(i64::MAX).unwrap());
}

#[test]
fn density_variation_outside_0_to_1_is_rejected() {
    let text = base();
    for bad in ["-0.1", "1.5", "nan"] {
        let t = text.replace(
            "density_variation = 0.5",
            &format!("density_variation = {bad}"),
        );
        invalid_field(&t, "vegetation.density_variation");
    }
    for ok in ["0.0", "1.0"] {
        let t = text.replace(
            "density_variation = 0.5",
            &format!("density_variation = {ok}"),
        );
        assert!(Project::parse(&t).is_ok(), "density_variation {ok}");
    }
    assert!(
        (Project::parse(&base())
            .unwrap()
            .vegetation
            .density_variation
            - 0.5)
            .abs()
            < 1e-12
    );
}

#[test]
fn belt_pine_sink_range_is_checked() {
    let text = base();
    let p = Project::parse(&text).unwrap();
    assert_eq!(p.vegetation.belt_pine_sink_m, (2.5, 2.9));
    assert_eq!(p.vegetation.belt_pine_scale, (1.0, 1.0));
    let with = |line: &str| {
        text.replace(
            "density_variation = 0.5\n",
            &format!("density_variation = 0.5\n{line}\n"),
        )
    };
    for bad in [
        "[-1.0, 1.0]",
        "[0.5, 20.5]",
        "[nan, 1.0]",
        "[0.5, nan]",
        "[1.0, 0.5]",
    ] {
        invalid_field(
            &with(&format!("belt_pine_sink_m = {bad}")),
            "vegetation.belt_pine_sink_m",
        );
    }
    // the single number of the unreleased key is not accepted any more
    assert!(Project::parse(&with("belt_pine_sink_m = 1.0")).is_err());
    for bad in ["[0.0, 1.0]", "[1.2, 1.0]", "[1.0, 11.0]"] {
        invalid_field(
            &with(&format!("belt_pine_scale = {bad}")),
            "vegetation.belt_pine_scale",
        );
    }
    let ok = Project::parse(&with(
        "belt_pine_sink_m = [0.0, 20.0]\nbelt_pine_scale = [0.7, 0.7]",
    ))
    .unwrap();
    assert_eq!(ok.vegetation.belt_pine_sink_m, (0.0, 20.0));
    assert_eq!(ok.vegetation.belt_pine_scale, (0.7, 0.7));
    let none = Project::parse(&with("belt_pine_sink_m = [0, 0]")).unwrap();
    assert_eq!(none.vegetation.belt_pine_sink_m, (0.0, 0.0));
}

/// A project file with the lines `entries` of `[[mods]]` tables at its end.
fn with_mods(entries: &[&str]) -> String {
    let mut text = base();
    for entry in entries {
        text.push_str("\n[[mods]]\n");
        text.push_str(entry);
        text.push('\n');
    }
    text
}

#[test]
fn mods_round_trip_and_default_empty() {
    let plain = Project::parse(&base()).unwrap();
    assert_eq!(plain.mods, []);
    // a project without mods is written as before
    assert!(!toml::to_string(&plain).unwrap().contains("mods"));

    let mut project = plain.clone();
    project.mods = vec![
        ModRef {
            workshop_id: Some(1_559_212_036),
            name: "Community Framework".into(),
            folder: None,
        },
        ModRef {
            workshop_id: None,
            name: "My tents".into(),
            folder: Some("@my tents".into()),
        },
    ];
    let dir = tempfile::tempdir().unwrap();
    project.save(dir.path()).unwrap();
    assert_eq!(Project::load(dir.path()).unwrap(), project);
}

#[test]
fn a_folder_with_a_separator_is_rejected() {
    for folder in [
        "a/b", "a\\\\b", "..", ".", "", "C:", "C:x", "/abs", "a\\u0007",
    ] {
        let toml = with_mods(&[&format!("name = \"x\"\nfolder = \"{folder}\"")]);
        invalid_field(&toml, "mods 1");
    }
    let long = "a".repeat(256);
    invalid_field(
        &with_mods(&[&format!("name = \"x\"\nfolder = \"{long}\"")]),
        "folder",
    );
}

#[test]
fn a_bad_mod_entry_is_named() {
    for (entry, field) in [
        ("name = \"x\"", "workshop_id"),
        (
            "name = \"x\"\nworkshop_id = 1\nfolder = \"a\"",
            "workshop_id",
        ),
        ("name = \"x\"\nworkshop_id = 0", "workshop_id"),
        ("name = \"\"\nworkshop_id = 1", "name"),
        ("name = \"a\\nb\"\nworkshop_id = 1", "name"),
    ] {
        invalid_field(&with_mods(&[entry]), field);
    }
    invalid_field(
        &with_mods(&[
            "name = \"x\"\nworkshop_id = 1",
            "name = \"y\"\nworkshop_id = 1",
        ]),
        "mods 2",
    );
    invalid_field(
        &with_mods(&[
            "name = \"x\"\nfolder = \"Tent\"",
            "name = \"y\"\nfolder = \"tent\"",
        ]),
        "mods 2",
    );
    let many: Vec<String> = (1..=257)
        .map(|n| format!("name = \"x\"\nworkshop_id = {n}"))
        .collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    invalid_field(&with_mods(&many), "mods");
}

#[test]
fn mods_can_be_set_by_path_on_a_project_without_any() {
    let project = Project::parse(&base()).unwrap();
    let set = project
        .with_value(
            "mods",
            serde_json::json!([{ "workshop_id": 7, "name": "Seven" }]),
        )
        .unwrap();
    assert_eq!(set.mods.len(), 1);
    assert_eq!(set.mods[0].workshop_id, Some(7));
}

#[test]
fn what_cannot_be_added_to_the_mods_says_why() {
    let workshop = |id: u64| ModRef {
        workshop_id: Some(id),
        name: "w".to_string(),
        folder: None,
    };
    let folder = |folder: &str| ModRef {
        workshop_id: None,
        name: folder.to_string(),
        folder: Some(folder.to_string()),
    };
    let chosen = [workshop(1), folder("Tent")];
    assert_eq!(why_not_add(&chosen, &workshop(2)), None);
    assert_eq!(why_not_add(&chosen, &workshop(1)), Some(CannotAdd::Chosen));
    assert_eq!(
        why_not_add(&chosen, &folder("Tent")),
        Some(CannotAdd::Chosen)
    );
    assert_eq!(
        why_not_add(&chosen, &folder("tent")),
        Some(CannotAdd::FolderNameTaken)
    );
    assert_eq!(
        why_not_add(&chosen, &folder("   ")),
        Some(CannotAdd::Unstorable)
    );
    let full: Vec<ModRef> = (1..=256).map(workshop).collect();
    assert_eq!(why_not_add(&full, &workshop(999)), Some(CannotAdd::Full));
}

#[test]
fn the_depth_of_a_lake_bed_is_a_bounded_setting() {
    // `[water] lake_depth_m` is how far a lake's bed lies below its level: the depth a player swims in at the lowest, so
    // that no lake is dug shallower than a player can swim, and 30 m at the highest, where a lake stops being a lake.
    let defaults = Project::parse(&base()).unwrap();
    assert!(close(
        defaults.water.lake_depth_m,
        naves_core::water::DEFAULT_LAKE_DEPTH_M
    ));
    let with = |settings: &str| format!("{}\n{settings}\n", base());
    let deep = Project::parse(&with("[water]\nlake_depth_m = 2.5")).unwrap();
    assert!(close(deep.water.lake_depth_m, 2.5));
    // the edges are the swimming depth and 30 m
    for depth in ["1.5", "30"] {
        let text = with(&format!("[water]\nlake_depth_m = {depth}"));
        assert!(Project::parse(&text).is_ok(), "{depth} is out of bounds");
    }
    for depth in ["1.0", "30.5", "nan", "-3"] {
        invalid_field(
            &with(&format!("[water]\nlake_depth_m = {depth}")),
            "lake_depth_m",
        );
    }
}

#[test]
fn water_is_built_unless_the_project_turns_it_off() {
    let mut p = Project::new("x", 47.0, 12.0, 4000.0);
    assert!(p.water.build);
    // a file that says only the depth, as an older one, builds it
    p.water.lake_depth_m = 4.0;
    let text = toml::to_string(&p).unwrap();
    assert!(!text.contains("build"), "{text}");
    assert!(toml::from_str::<Project>(&text).unwrap().water.build);
    for p in [p, Project::new("y", 47.0, 12.0, 4000.0)] {
        let off = p
            .with_value("water.build", serde_json::json!(false))
            .unwrap();
        assert!(!off.water.build);
        let text = toml::to_string(&off).unwrap();
        assert!(text.contains("build = false"), "{text}");
        assert!(!toml::from_str::<Project>(&text).unwrap().water.build);
    }
}

#[test]
fn crosses_are_built_unless_the_project_turns_them_off() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    assert!(p.crosses.build);
    // the default section is left out of the file, and a file without it builds the crosses
    assert!(!toml::to_string(&p).unwrap().contains("[crosses]"));
    assert!(Project::parse(&base()).unwrap().crosses.build);
    for p in [p, Project::new("y", 47.0, 12.0, 4000.0)] {
        let off = p
            .with_value("crosses.build", serde_json::json!(false))
            .unwrap();
        assert!(!off.crosses.build);
        let text = toml::to_string(&off).unwrap();
        assert!(
            text.contains("[crosses]") && text.contains("build = false"),
            "{text}"
        );
        assert!(!Project::parse(&text).unwrap().crosses.build);
    }
    // the section is known to the parser and it has no other field
    let with = |settings: &str| format!("{}\n{settings}\n", base());
    assert!(Project::parse(&with("[crosses]\nbuild = true")).is_ok());
    let error = Project::parse(&with("[crosses]\nheight = 3"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("height"), "{error}");
}

#[test]
fn the_depth_of_a_lake_bed_round_trips() {
    let text = format!("{}\n[water]\nlake_depth_m = 4.0\n", base());
    let p = Project::parse(&text).unwrap();
    assert!(close(p.water.lake_depth_m, 4.0));
    let again = Project::parse(&toml::to_string(&p).unwrap()).unwrap();
    assert!(close(again.water.lake_depth_m, 4.0));
    // a project that leaves the section out keeps the default, and the section is written only when it differs
    let plain = Project::new("x", 47.0, 12.0, 4000.0);
    let saved = toml::to_string(&plain).unwrap();
    assert!(
        !saved.contains("[water]"),
        "saving must not add the section:\n{saved}"
    );
}

#[test]
fn with_value_sets_forest_objects_and_rocks_of_a_default_project() {
    let p = Project::new("x", 47.0, 12.0, 4000.0);
    let q = p
        .with_value("rocks.colour", serde_json::json!("bright"))
        .unwrap();
    assert_eq!(q.rocks.colour, RockColour::Bright);
    assert!(close(q.rocks.density, 1.0));
    // what is set stays, and back at the defaults the table can be set again
    let q = q
        .with_value("rocks.density", serde_json::json!(2.0))
        .unwrap();
    assert_eq!(q.rocks.colour, RockColour::Bright);
    let q = p
        .with_value("forest_objects.anthill", serde_json::json!(3.0))
        .unwrap();
    assert!(close(q.forest_objects.anthill, 3.0));
    assert!(close(q.forest_objects.feed_rack, 3.0));
    let q = q
        .with_value("forest_objects.anthill", serde_json::json!(10.0))
        .unwrap();
    assert_eq!(q, p);
    assert!(
        q.with_value("forest_objects.wood_piles", serde_json::json!(0.0))
            .is_ok()
    );
}

#[test]
fn buildings_have_defaults_and_a_table_of_them_does_no_harm() {
    let project = Project::new("Test", 47.5, 12.9, 8192.0);
    assert!(project.buildings.enabled);
    assert!(close(project.buildings.density, 0.155));
    assert_eq!(project.buildings.seed, 0);
    assert!(
        !toml::to_string_pretty(&project)
            .unwrap()
            .contains("[buildings]")
    );
    let set = Project::parse(&format!(
        "{}\n[buildings]\nenabled = false\ndensity = 0.4\nseed = 7\n",
        base()
    ))
    .unwrap();
    assert!(!set.buildings.enabled);
    assert!(close(set.buildings.density, 0.4));
    assert_eq!(set.buildings.seed, 7);
    let changed = project
        .with_value("buildings.density", serde_json::json!(0.2))
        .unwrap();
    assert!(close(changed.buildings.density, 0.2));
}

#[test]
fn density_over_0_4_is_an_error() {
    for bad in ["0.41", "-0.1", "nan", "inf"] {
        invalid_field(
            &format!("{}\n[buildings]\ndensity = {bad}\n", base()),
            "buildings.density",
        );
    }
    let mut project = Project::new("Test", 47.5, 12.9, 8192.0);
    project.buildings.seed = u64::MAX;
    let dir = tempfile::tempdir().unwrap();
    let error = project.save(dir.path()).unwrap_err().to_string();
    assert!(error.contains("buildings.seed"), "{error}");
    assert!(Project::parse(&format!("{}\n[buildings]\nhouses = 3\n", base())).is_err());
}
