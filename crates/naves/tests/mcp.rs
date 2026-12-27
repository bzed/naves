// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The MCP server: `naves mcp <dir>` driven over stdio by an rmcp client.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::path::{Path, PathBuf};

use base64::Engine as _;
use naves_core::edits::{By, ClassSet, GroundEdits, NewGroundArea};
use naves_core::heightmap::MapGeo;
use naves_core::surface::SurfaceClass;
use naves_export::testing::FakeEnv;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};

type Client = RunningService<RoleClient, ()>;

struct Fixture {
    _root: tempfile::TempDir,
    proj: PathBuf,
    client: Client,
    /// The fake tools the server finds, as a test needs them to make the same build.
    fakes: FakeEnv,
}

/// A project with the Königssee DEM and a running `naves mcp` on it, using fake external tools.
async fn start() -> Fixture {
    start_with(false).await
}

/// Like [`start`], with the land cover and OSM crops of the Königssee as sources when `sources` is set.
async fn start_with(sources: bool) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&root.path().join("fake")).unwrap();
    let proj = root.path().join("proj");
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dem/koenigssee.tif");
    std::fs::copy(fixture, proj.join("dem/koenigssee.tif")).unwrap();
    let mut p = naves_core::project::Project::new("Test", 47.55, 12.975, 1500.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    // 1500 m on 256 vertices: terrain cells the game client shows
    p.scale.horizontal = 1.0;
    p.sources.dem = vec!["dem/koenigssee.tif".into()];
    if sources {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        for (dir, name) in [
            ("landcover", "koenigssee.tif"),
            ("osm", "koenigssee.osm.pbf"),
        ] {
            std::fs::create_dir_all(proj.join(dir)).unwrap();
            std::fs::copy(fixtures.join(dir).join(name), proj.join(dir).join(name)).unwrap();
        }
        p.sources.land_cover = vec!["landcover/koenigssee.tif".into()];
        p.sources.osm = vec!["osm/koenigssee.osm.pbf".into()];
    }
    naves_export::testing::without_forest_objects_and_rocks(&mut p);
    p.save(&proj).unwrap();
    if sources {
        naves_export::osm_import::import(&proj, &p, false).unwrap();
    }

    let home = root.path().to_path_buf();
    let command = tokio::process::Command::new(env!("CARGO_BIN_EXE_naves")).configure(|cmd| {
        cmd.arg("mcp")
            .arg(&proj)
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("PATH", home.join("no-bin"));
        for (key, value) in fakes.env() {
            cmd.env(key, value);
        }
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            cmd.env("LLVM_PROFILE_FILE", profile);
        }
    });
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    Fixture {
        _root: root,
        proj,
        client,
        fakes,
    }
}

/// Like [`start`], with the OSM highways of the Königssee as a source; without `tools` no external tool
/// can be found.
async fn start_roads(tools: bool) -> Fixture {
    start_roads_scaled(tools, 1.0).await
}

/// [`start_roads`] with the heights of the ground multiplied by `height`: at 2 the roads are steep enough
/// for findings (where roads meet without a junction piece one lies on top of the other, so the
/// fixture has none of its own at 1).
async fn start_roads_scaled(tools: bool, height: f64) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&root.path().join("fake")).unwrap();
    let proj = root.path().join("proj");
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dem/koenigssee.tif");
    std::fs::copy(fixture, proj.join("dem/koenigssee.tif")).unwrap();
    let mut p = naves_core::project::Project::new("Test", 47.55, 12.975, 1500.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    // 1500 m on 256 vertices: terrain cells the game client shows
    p.scale.horizontal = 1.0;
    p.scale.height = height;
    p.sources.dem = vec!["dem/koenigssee.tif".into()];
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::copy(
        fixtures.join("osm/koenigssee_roads.osm.pbf"),
        proj.join("osm/roads.osm.pbf"),
    )
    .unwrap();
    p.sources.osm = vec!["osm/roads.osm.pbf".into()];
    naves_export::testing::without_forest_objects_and_rocks(&mut p);
    p.save(&proj).unwrap();
    naves_export::osm_import::import(&proj, &p, false).unwrap();

    let home = root.path().to_path_buf();
    let command = tokio::process::Command::new(env!("CARGO_BIN_EXE_naves")).configure(|cmd| {
        cmd.arg("mcp")
            .arg(&proj)
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("PATH", home.join("no-bin"));
        if tools {
            for (key, value) in fakes.env() {
                cmd.env(key, value);
            }
        }
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            cmd.env("LLVM_PROFILE_FILE", profile);
        }
    });
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    Fixture {
        _root: root,
        proj,
        client,
        fakes,
    }
}

async fn call(f: &Fixture, tool: &'static str, args: Value) -> CallToolResult {
    let params = CallToolRequestParams::new(tool).with_arguments(args.as_object().unwrap().clone());
    f.client.call_tool(params).await.unwrap()
}

fn text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn lists_tools() {
    let f = start().await;
    let mut names: Vec<String> = f
        .client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "bridge_replace",
            "build",
            "catalog_search",
            "ground_area_add",
            "ground_area_change",
            "ground_delete",
            "ground_list",
            "ground_stroke_add",
            "guide",
            "heightmap_stats",
            "imagery_fetch",
            "imagery_options",
            "model_change",
            "model_place",
            "object_delete",
            "object_edit",
            "objects_list",
            "osm_features",
            "osm_import",
            "osm_kinds",
            "project_get",
            "project_set",
            "render_topdown",
            "road_add",
            "road_delete",
            "road_modify",
            "road_reset",
            "roads_list",
            "roads_stats",
            "terrain_delete",
            "terrain_list",
            "terrain_shape_add",
            "terrain_shape_change",
            "terrain_stroke_add",
            "validation_list"
        ]
    );
}

/// The names of the guide's "## Tools" section: one line per tool, a dash, the name in backticks and what
/// the tool is for.
fn guide_tools(guide: &str) -> Vec<String> {
    let mut inside = false;
    let mut names = Vec::new();
    for line in guide.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            inside = heading.trim() == "Tools";
            continue;
        }
        // a bullet names its tools in backticks, after the word that groups them; a continued line goes on
        if inside && (line.starts_with("- ") || line.starts_with("  ")) {
            let without_notes: String = line
                .split('(')
                .enumerate()
                .map(|(i, part)| {
                    if i == 0 {
                        part
                    } else {
                        part.split_once(')').map_or("", |(_, rest)| rest)
                    }
                })
                .collect();
            names.extend(
                without_notes
                    .split('`')
                    .skip(1)
                    .step_by(2)
                    .filter(|name| name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
                    .map(str::to_string),
            );
        }
    }
    names
}

#[tokio::test]
async fn the_guide_fits_a_prompt_and_takes_no_arguments() {
    let f = start().await;
    let tool = f
        .client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.name == "guide")
        .unwrap();
    let schema = serde_json::to_value(&tool.input_schema).unwrap();
    assert_eq!(schema["properties"], json!({}), "{schema}");
    let result = call(&f, "guide", json!({})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let guide = text(&result);
    assert!(guide.len() <= 12_000, "the guide is {} bytes", guide.len());
    assert!(guide.contains("naves.toml"), "{guide}");
}

#[tokio::test]
async fn the_guide_names_exactly_the_tools_of_this_server() {
    let f = start().await;
    let guide = text(&call(&f, "guide", json!({})).await);
    let mut named = guide_tools(&guide);
    named.sort();
    let mut served: Vec<String> = f
        .client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    served.sort();
    assert_eq!(named, served, "{guide}");
    // the standalone server has no view, and the guide leaves the placeholders of the build behind
    assert!(!guide.contains("view_get"), "{guide}");
    assert!(!guide.contains("<!--"), "{guide}");
}

/// The ids of every rule must be in the tool description of `validation_list`, in `mcp.md` and in
/// `troubleshooting.md`: the lists drifted when a rule was added.
#[tokio::test]
async fn every_rule_is_documented_where_rules_are_listed() {
    use naves_core::validate::Rule;
    let f = start().await;
    let tools = f.client.list_all_tools().await.unwrap();
    let description = tools
        .iter()
        .find(|t| t.name == "validation_list")
        .and_then(|t| t.description.as_deref().map(str::to_string))
        .unwrap();
    let manual = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/manual/src");
    let mcp = std::fs::read_to_string(manual.join("mcp.md")).unwrap();
    let troubleshooting = std::fs::read_to_string(manual.join("troubleshooting.md")).unwrap();
    let mut missing = Vec::new();
    for rule in Rule::ALL {
        let id = rule.id();
        for (place, text) in [
            ("the validation_list description", &description),
            ("mcp.md", &mcp),
            ("troubleshooting.md", &troubleshooting),
        ] {
            // the build alone reports these; the MCP tools never list them
            let skip = rule.is_build_only() && place != "troubleshooting.md";
            if !skip && !text.contains(id) {
                missing.push(format!("{id} is not in {place}"));
            }
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}

/// Every kind id is in the description of `osm_kinds` and in `mcp.md`: the lists drifted when a kind was added.
#[tokio::test]
async fn every_osm_kind_is_listed_where_kinds_are_listed() {
    use naves_core::osmkind::Kind;
    let f = start().await;
    let tools = f.client.list_all_tools().await.unwrap();
    let description = tools
        .iter()
        .find(|t| t.name == "osm_kinds")
        .and_then(|t| t.description.as_deref().map(str::to_string))
        .unwrap();
    let manual = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/manual/src");
    let mcp = std::fs::read_to_string(manual.join("mcp.md")).unwrap();
    let listed: Vec<&str> = description
        .split("Kinds: ")
        .nth(1)
        .and_then(|rest| rest.split('.').next())
        .unwrap()
        .split(", ")
        .collect();
    let mut missing = Vec::new();
    for kind in Kind::ALL {
        if !listed.contains(&kind.id()) {
            missing.push(format!("{} is not in the osm_kinds description", kind.id()));
        }
        if !mcp.contains(&format!("`{}`", kind.id())) {
            missing.push(format!("{} is not in mcp.md", kind.id()));
        }
    }
    assert_eq!(listed.len(), Kind::ALL.len(), "{listed:?}");
    assert!(missing.is_empty(), "{missing:#?}");
}

#[tokio::test]
async fn imagery_options_lists_the_same() {
    use naves_core::heightmap::MapGeo;
    use naves_core::imagery::catalog::{catalog, options_for};
    let f = start().await;
    let result = call(&f, "imagery_options", json!({})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let listed: Value = serde_json::from_str(&text(&result)).unwrap();
    let project = naves_core::project::Project::load(&f.proj).unwrap();
    let window = MapGeo::new(&project).unwrap().window(0.0).unwrap();
    let expected = options_for(&catalog(None).unwrap(), window);
    let got: Vec<&str> = listed["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_str().unwrap())
        .collect();
    let want: Vec<&str> = expected.iter().map(|o| o.source.id.as_str()).collect();
    assert_eq!(got, want);
    let nc = listed["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == "eox-cloudless-2025")
        .unwrap();
    assert_eq!(nc["non_commercial"], true);
    assert_eq!(nc["licence"], "CC BY-NC-SA 4.0");
    assert!(listed["area"]["west"].as_f64().unwrap() < listed["area"]["east"].as_f64().unwrap());
}

#[tokio::test]
async fn imagery_fetch_takes_no_url() {
    let f = start().await;
    let tools = f.client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "imagery_fetch").unwrap();
    let schema = serde_json::to_value(&tool.input_schema).unwrap();
    let mut properties: Vec<&str> = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    properties.sort_unstable();
    assert_eq!(
        properties,
        ["from", "id", "to"],
        "ids from the catalogue only: no address"
    );
    // an unknown id is an error that names the ids there are, and the project stays as it was
    let before = std::fs::read(f.proj.join("naves.toml")).unwrap();
    let result = call(
        &f,
        "imagery_fetch",
        json!({"id": "https://example.org/x.tif"}),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("sentinel2-scenes"),
        "{}",
        text(&result)
    );
    assert_eq!(std::fs::read(f.proj.join("naves.toml")).unwrap(), before);
}

#[tokio::test]
async fn project_get_returns_the_project() {
    let f = start().await;
    let result = call(&f, "project_get", json!({})).await;
    assert_ne!(result.is_error, Some(true));
    let project: Value = serde_json::from_str(&text(&result)).unwrap();
    assert_eq!(project["name"], "Test");
    assert_eq!(project["grid"]["terrain_size"], 256);
}

#[tokio::test]
async fn set_validates() {
    let f = start().await;
    let before = std::fs::read(f.proj.join("naves.toml")).unwrap();
    let bad = call(
        &f,
        "project_set",
        json!({"path": "scale.horizontal", "value": 3}),
    )
    .await;
    assert_eq!(bad.is_error, Some(true));
    assert!(text(&bad).contains("horizontal"), "{}", text(&bad));
    assert_eq!(
        std::fs::read(f.proj.join("naves.toml")).unwrap(),
        before,
        "naves.toml unchanged"
    );

    let good = call(
        &f,
        "project_set",
        json!({"path": "scale.height", "value": 0.75}),
    )
    .await;
    assert_ne!(good.is_error, Some(true), "{}", text(&good));
    let saved = naves_core::project::Project::load(&f.proj).unwrap();
    assert!((saved.scale.height - 0.75).abs() < 1e-9);
    let returned: Value = serde_json::from_str(&text(&good)).unwrap();
    assert_eq!(returned["scale"]["height"], 0.75);
}

#[tokio::test]
async fn set_rejects_unknown_fields_and_survives() {
    let f = start().await;
    for args in [
        json!({"path": "nope", "value": 1}),
        json!({"path": "", "value": 1}),
        json!({"path": "scale.height", "value": "high"}),
    ] {
        let result = call(&f, "project_set", args).await;
        assert_eq!(result.is_error, Some(true), "{}", text(&result));
    }
    // the server still answers
    assert_ne!(
        call(&f, "project_get", json!({})).await.is_error,
        Some(true)
    );
}

#[tokio::test]
async fn heightmap_stats_describe_the_map() {
    let f = start().await;
    let result = call(&f, "heightmap_stats", json!({})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let stats: Value = serde_json::from_str(&text(&result)).unwrap();
    assert_eq!(stats["size"], 256);
    assert!(stats["min"].as_f64().unwrap() < stats["max"].as_f64().unwrap());
    assert!((stats["map_size_m"].as_f64().unwrap() - 1500.0).abs() < 1e-6);
}

#[tokio::test]
async fn render_returns_png() {
    let f = start().await;
    let args = json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 300, "overlay": "hillshade"});
    let result = call(&f, "render_topdown", args).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let image = result
        .content
        .iter()
        .find_map(|c| c.as_image())
        .expect("image content");
    assert_eq!(image.mime_type, "image/png");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image.data)
        .unwrap();
    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
    assert_eq!(decoded.width(), 300);
}

/// The colours of a rendered PNG and how often each occurs.
fn colours(result: &CallToolResult) -> std::collections::BTreeMap<[u8; 3], usize> {
    let image = result.content.iter().find_map(|c| c.as_image()).unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image.data)
        .unwrap();
    let mut seen = std::collections::BTreeMap::new();
    for pixel in image::load_from_memory(&bytes).unwrap().to_rgb8().pixels() {
        *seen.entry(pixel.0).or_insert(0) += 1;
    }
    seen
}

#[tokio::test]
async fn render_topdown_shows_surfaces() {
    let f = start_with(true).await;
    let args = json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 300, "overlay": "surface"});
    let result = call(&f, "render_topdown", args).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let seen = colours(&result);
    assert!(
        seen.contains_key(&SurfaceClass::WaterBed.rgb()),
        "the lake is a water bed: {seen:?}"
    );
    assert!(
        seen.contains_key(&SurfaceClass::ForestConifer.rgb()),
        "trees are the conifer floor: {seen:?}"
    );
}

/// Points the project at the Sentinel-2 crop (12.9697–12.9789 °E, 47.5542–47.5600 °N) as its imagery.
async fn use_the_sentinel_crop(f: &Fixture) {
    std::fs::create_dir_all(f.proj.join("imagery")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/imagery/sentinel2_crop.tif"),
        f.proj.join("imagery/s2.tif"),
    )
    .unwrap();
    for (path, value) in [
        ("area.center_lat", json!(47.557)),
        ("area.center_lon", json!(12.9743)),
        ("area.real_extent_m", json!(500)),
        (
            "sources.imagery",
            json!([{
                "path": "imagery/s2.tif",
                "attribution": "Contains modified Copernicus Sentinel data 2025",
                "licence": "Copernicus Sentinel data, free and open"
            }]),
        ),
    ] {
        let result = call(f, "project_set", json!({"path": path, "value": value})).await;
        assert_ne!(result.is_error, Some(true), "{path}: {}", text(&result));
    }
}

#[tokio::test]
async fn render_topdown_shows_imagery() {
    let f = start().await;
    use_the_sentinel_crop(&f).await;
    let args = json!({"x0": 0, "y0": 0, "x1": 250, "y1": 250, "px": 200, "overlay": "imagery"});
    let result = call(&f, "render_topdown", args).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let seen = colours(&result);
    assert!(
        seen.len() > 20,
        "a photograph has many colours, not a checkered gap: {} colours",
        seen.len()
    );
}

#[tokio::test]
async fn imagery_overlay_follows_the_file_list() {
    let f = start().await;
    let args = json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 50, "overlay": "imagery"});
    let result = call(&f, "render_topdown", args.clone()).await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("sources.imagery"),
        "{}",
        text(&result)
    );
    // the same server notices the new list
    use_the_sentinel_crop(&f).await;
    let args = json!({"x0": 0, "y0": 0, "x1": 250, "y1": 250, "px": 50, "overlay": "imagery"});
    let result = call(&f, "render_topdown", args).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    // and an empty list again
    let result = call(
        &f,
        "project_set",
        json!({"path": "sources.imagery", "value": []}),
    )
    .await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let args = json!({"x0": 0, "y0": 0, "x1": 250, "y1": 250, "px": 50, "overlay": "imagery"});
    assert_eq!(call(&f, "render_topdown", args).await.is_error, Some(true));
}

#[tokio::test]
async fn surfaces_without_sources_follow_the_rules() {
    let f = start().await;
    let args = json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 100, "overlay": "surface"});
    let seen = colours(&call(&f, "render_topdown", args).await);
    assert!(
        seen.keys()
            .all(|c| *c == [0x4a, 0x7a, 0x3a] || *c == [0x8a, 0x87, 0x80]),
        "{seen:?}"
    );
}

/// Writes `edits/ground.toml` with a tarmac area of `half` metres around the map point `(x, y)`.
fn ground_area(proj: &Path, x: f64, y: f64, half: f64) {
    let project = naves_core::project::Project::load(proj).unwrap();
    let geo = MapGeo::new(&project).unwrap();
    let corner = |dx: f64, dy: f64| geo.to_geo(x + dx, y + dy).unwrap();
    let mut edits = GroundEdits::default();
    edits
        .add_area(NewGroundArea {
            ring: vec![
                corner(-half, -half),
                corner(half, -half),
                corner(half, half),
                corner(-half, half),
            ],
            class: Some(ClassSet::Class(SurfaceClass::Tarmac)),
            edge_m: None,
            by: By::User,
        })
        .unwrap();
    edits.save(proj).unwrap();
}

#[tokio::test]
async fn mcp_surfaces_follow_ground_file() {
    let f = start_with(true).await;
    let args = json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 200, "overlay": "surface"});
    let before = colours(&call(&f, "render_topdown", args.clone()).await);
    assert!(
        !before.contains_key(&SurfaceClass::Tarmac.rgb()),
        "nothing painted tarmac yet: {before:?}"
    );
    // the roads of the same server: a change to the ground edits is no change to them
    let roads = call(&f, "roads_stats", json!({})).await;
    assert_ne!(roads.is_error, Some(true), "{}", text(&roads));

    // Without the game's files a rebuild of the roads fails ("Roads need the game's files"): a roads_list that
    // still answers after the ground edit comes from the cache.
    std::fs::remove_dir_all(f.proj.parent().unwrap().join("fake")).unwrap();
    ground_area(&f.proj, 700.0, 700.0, 60.0);
    let after = colours(&call(&f, "render_topdown", args).await);
    assert!(
        after.contains_key(&SurfaceClass::Tarmac.rgb()),
        "the ground edit is on the map: {after:?}"
    );
    let roads_after = call(&f, "roads_stats", json!({})).await;
    assert_ne!(
        roads_after.is_error,
        Some(true),
        "the roads come from the cache: {}",
        text(&roads_after)
    );
    assert_eq!(text(&roads_after), text(&roads), "the roads are the same");
}

#[tokio::test]
async fn render_caps_the_width() {
    let f = start().await;
    let args = json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 100_000, "overlay": "height"});
    let result = call(&f, "render_topdown", args).await;
    let image = result
        .content
        .iter()
        .find_map(|c| c.as_image())
        .expect("image content");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image.data)
        .unwrap();
    assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 2048);
}

#[tokio::test]
async fn render_rejects_bad_bounds() {
    let f = start().await;
    for args in [
        json!({"x0": 10, "y0": 0, "x1": 5, "y1": 750, "px": 100, "overlay": "slope"}),
        json!({"x0": 0, "y0": 0, "x1": 750, "y1": 0, "px": 100, "overlay": "slope"}),
        json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 0, "overlay": "slope"}),
        json!({"x0": 0, "y0": 0, "x1": 1e300, "y1": 1e-300, "px": 100, "overlay": "slope"}),
    ] {
        let result = call(&f, "render_topdown", args.clone()).await;
        assert_eq!(result.is_error, Some(true), "{args}: {}", text(&result));
    }
}

#[tokio::test]
async fn build_runs_and_reports_the_paths() {
    let f = start().await;
    let result = call(&f, "build", json!({})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let out: Value = serde_json::from_str(&text(&result)).unwrap();
    assert!(out["mod_dir"].as_str().unwrap().ends_with("@naves_test"));
    assert!(
        out["mission_dir"]
            .as_str()
            .unwrap()
            .ends_with("dayzOffline.test")
    );
    assert!(out["warnings"].is_array());
    // the lot stage is on in this release: its line is in the result
    assert!(out["lots"].is_string(), "{out}");
    assert!(out.get("smoothing").is_some(), "{out}");
    assert!(
        f.proj
            .join("build/@naves_test/addons/naves_test.pbo")
            .is_file()
    );
}

async fn highest(f: &Fixture) -> f64 {
    let stats = call(f, "heightmap_stats", json!({})).await;
    let stats: Value = serde_json::from_str(&text(&stats)).unwrap();
    stats.get("max").unwrap().as_f64().unwrap()
}

#[tokio::test]
async fn a_project_edited_outside_mcp_is_noticed() {
    let f = start().await;
    let before = highest(&f).await;
    let mut project = naves_core::project::Project::load(&f.proj).unwrap();
    project.scale.height *= 2.0;
    project.save(&f.proj).unwrap();
    let after = highest(&f).await;
    assert!((after - before * 2.0).abs() < 1.0, "{before} then {after}");
}

#[tokio::test]
async fn parallel_changes_all_arrive() {
    let f = start().await;
    for round in 1..=20_u32 {
        let value = 0.5 + f64::from(round) / 100.0;
        let (a, b) = tokio::join!(
            call(
                &f,
                "project_set",
                json!({"path": "scale.height", "value": value})
            ),
            call(
                &f,
                "project_set",
                json!({"path": "scale.horizontal", "value": value})
            ),
        );
        assert_ne!(a.is_error, Some(true));
        assert_ne!(b.is_error, Some(true));
        let saved = naves_core::project::Project::load(&f.proj).unwrap();
        assert!((saved.scale.height - value).abs() < 1e-9, "round {round}");
        assert!(
            (saved.scale.horizontal - value).abs() < 1e-9,
            "round {round}"
        );
    }
}

// --- roads ---------------------------------------------------------------------------------------------------------

fn png_of(result: &CallToolResult) -> image::RgbaImage {
    let data = result
        .content
        .iter()
        .find_map(|c| c.as_image().map(|i| i.data.clone()))
        .expect("an image in the result");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap();
    image::load_from_memory(&bytes).unwrap().to_rgba8()
}

fn whole_map(extra: &Value) -> Value {
    let mut args = json!({ "x0": 0.0, "y0": 0.0, "x1": 750.0, "y1": 750.0, "px": 375, "overlay": "hillshade" });
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    args
}

#[tokio::test]
async fn render_topdown_without_layers_does_not_generate() {
    // no tool can be found: a render that generated the roads would fail
    let f = start_roads(false).await;
    let result = call(&f, "render_topdown", whole_map(&json!({}))).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let _ = png_of(&result);
    let layers_only = call(
        &f,
        "render_topdown",
        whole_map(&json!({ "layers": ["too_steep_to_walk"] })),
    )
    .await;
    assert_ne!(layers_only.is_error, Some(true), "{}", text(&layers_only));
}

#[tokio::test]
async fn render_topdown_with_layers_matches_composited_layers() {
    let f = start_roads(true).await;
    let plain = png_of(&call(&f, "render_topdown", whole_map(&json!({}))).await);
    let with = png_of(
        &call(
            &f,
            "render_topdown",
            whole_map(&json!({ "layers": ["roads", "drivable"] })),
        )
        .await,
    );
    assert_eq!(plain.dimensions(), with.dimensions());
    let changed = plain
        .pixels()
        .zip(with.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(changed > 50, "{changed} pixels differ");
    // the order of the ids does not matter
    let swapped = png_of(
        &call(
            &f,
            "render_topdown",
            whole_map(&json!({ "layers": ["drivable", "roads"] })),
        )
        .await,
    );
    assert_eq!(with, swapped);
    // and the picture is the base with the layers composited over it
    let alone = png_of(
        &call(
            &f,
            "render_topdown",
            whole_map(&json!({ "layers": ["roads"] })),
        )
        .await,
    );
    assert_ne!(alone, with);
}

#[tokio::test]
async fn an_unknown_layer_is_a_tool_error() {
    let f = start().await;
    let result = call(
        &f,
        "render_topdown",
        whole_map(&json!({ "layers": ["roads", "unicorns"] })),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    let message = text(&result);
    assert!(
        message.contains("unicorns") && message.contains("drivable"),
        "{message}"
    );
}

#[tokio::test]
async fn roads_stats_counts_the_network() {
    let f = start_roads(true).await;
    let result = call(&f, "roads_stats", json!({})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let stats: Value = serde_json::from_str(&text(&result)).unwrap();
    assert!(stats["pieces"].as_u64().unwrap() > 20, "{stats}");
    assert!(stats["stretches"].as_u64().unwrap() >= 1);
    assert!(stats["km_by_family"]["grav"].as_f64().unwrap() > 0.1);
}

/// The answers about the generated roads carry the warnings of the generation, such as why the plants are left out: a
/// tree cover file that is gone does not make them fail. Once it is back, they are made again.
#[tokio::test]
async fn the_answers_say_what_is_left_out() {
    let f = start_roads(true).await;
    let mut p = naves_core::project::Project::load(&f.proj).unwrap();
    p.sources.tree_cover = vec![naves_core::project::TreeCoverFile {
        path: "treecover/gone.tif".into(),
        attribution: "Test".to_string(),
        licence: "CC0".to_string(),
        non_commercial: false,
        low_growth: false,
    }];
    p.save(&f.proj).unwrap();
    for tool in ["roads_stats", "validation_list"] {
        let answer = json_of(&call(&f, tool, json!({})).await);
        let warnings = answer["warnings"].to_string();
        assert!(
            warnings.contains("left out") && warnings.contains("gone.tif"),
            "{tool}: {warnings}"
        );
    }
    // the file comes, and nothing else changes: it is looked at again
    std::fs::create_dir_all(f.proj.join("treecover")).unwrap();
    std::fs::write(f.proj.join("treecover/gone.tif"), b"no tiff").unwrap();
    let answer = json_of(&call(&f, "roads_stats", json!({})).await);
    let warnings = answer["warnings"].to_string();
    assert!(warnings.contains("cannot decode"), "{warnings}");
}

/// A server that runs while the game's plant archive is restored makes the map again, with the plants.
#[tokio::test]
async fn a_restored_plant_archive_is_noticed() {
    let f = start_roads(true).await;
    let plants = f.fakes.server.join("addons/plants.pbo");
    let bytes = std::fs::read(&plants).unwrap();
    std::fs::remove_file(&plants).unwrap();
    let warnings = json_of(&call(&f, "roads_stats", json!({})).await)["warnings"].to_string();
    assert!(warnings.contains("plants.pbo"), "{warnings}");
    std::fs::write(&plants, bytes).unwrap();
    let warnings = json_of(&call(&f, "roads_stats", json!({})).await)["warnings"].to_string();
    assert!(!warnings.contains("left out"), "{warnings}");
}

#[tokio::test]
async fn validation_list_filters_by_rule() {
    let f = start_roads_scaled(true, 2.0).await;
    let all: Value =
        serde_json::from_str(&text(&call(&f, "validation_list", json!({})).await)).unwrap();
    let all = all["violations"].as_array().unwrap();
    assert_ne!(all.len(), 0);
    for v in all {
        assert!(
            v["rule"].is_string()
                && v["x"].is_number()
                && v["y"].is_number()
                && v["message"].is_string()
        );
    }
    let rule = all[0]["rule"].as_str().unwrap().to_string();
    let only: Value = serde_json::from_str(&text(
        &call(&f, "validation_list", json!({ "rule": rule })).await,
    ))
    .unwrap();
    let only = only["violations"].as_array().unwrap();
    assert!(!only.is_empty() && only.len() <= all.len());
    assert!(only.iter().all(|v| v["rule"] == rule.as_str()));
    // the filter drops what has another rule
    let others = all.iter().filter(|v| v["rule"] != rule.as_str()).count();
    assert_eq!(only.len() + others, all.len());
    // a rule that exists and has no findings gives an empty list; one that does not exist is an error
    let none = call(&f, "validation_list", json!({ "rule": "road_in_water" })).await;
    assert_ne!(none.is_error, Some(true));
    let bad = call(&f, "validation_list", json!({ "rule": "nonsense" })).await;
    assert_eq!(bad.is_error, Some(true));
    assert!(text(&bad).contains("road_not_drivable"));
}

#[tokio::test]
async fn a_project_without_osm_has_empty_stats() {
    let f = start().await;
    let stats: Value =
        serde_json::from_str(&text(&call(&f, "roads_stats", json!({})).await)).unwrap();
    assert_eq!(stats["pieces"], 0);
    assert_eq!(stats["stretches"], 0);
    let list: Value =
        serde_json::from_str(&text(&call(&f, "validation_list", json!({})).await)).unwrap();
    assert_eq!(list["violations"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn roads_without_the_tools_say_which_are_missing() {
    let f = start_roads(false).await;
    let result = call(&f, "roads_stats", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("Roads need the game's files"),
        "{}",
        text(&result)
    );
}

async fn list_roads(f: &Fixture, args: Value) -> (CallToolResult, Value) {
    let result = call(f, "roads_list", args).await;
    let value = serde_json::from_str(&text(&result)).unwrap_or(Value::Null);
    (result, value)
}

#[tokio::test]
async fn roads_list_lists_the_highways_of_a_rectangle() {
    let f = start_roads(false).await;
    let (result, all) = list_roads(&f, json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let ways = all["ways"].as_array().unwrap();
    assert!(!ways.is_empty(), "{all}");
    for way in ways {
        assert!(way["id"].is_string(), "{way}");
        assert_eq!(way["origin"], "osm", "{way}");
        assert!(way["tags"]["highway"].is_string(), "{way}");
        assert!(way["points"].as_array().unwrap().len() >= 2, "{way}");
    }
    let (_, quarter) = list_roads(&f, json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750})).await;
    let n = quarter["ways"].as_array().unwrap().len();
    assert!(n > 0 && n < ways.len(), "{n} of {}", ways.len());
}

#[tokio::test]
async fn roads_list_cuts_at_the_limit() {
    let f = start_roads(false).await;
    let rect = json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500, "limit": 1});
    let (result, cut) = list_roads(&f, rect).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    assert_eq!(cut["ways"].as_array().unwrap().len(), 1);
    assert_eq!(cut["more"], true);
    let zero = json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500, "limit": 0});
    let (result, _) = list_roads(&f, zero).await;
    assert_eq!(result.is_error, Some(true));
}

#[tokio::test]
async fn roads_list_without_osm_is_empty() {
    let f = start().await;
    let (result, none) = list_roads(&f, json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    assert_eq!(none, json!({"ways": [], "more": false}));
}

#[tokio::test]
async fn roads_list_rejects_a_bad_rectangle() {
    let f = start_roads(false).await;
    let (result, _) = list_roads(&f, json!({"x0": 100, "y0": 0, "x1": 50, "y1": 10})).await;
    assert_eq!(result.is_error, Some(true));
}

#[tokio::test]
async fn a_damaged_edit_file_is_reported() {
    let f = start_roads(false).await;
    std::fs::create_dir_all(f.proj.join("edits")).unwrap();
    std::fs::write(f.proj.join("edits/ways.toml"), "not toml").unwrap();
    let (result, _) = list_roads(&f, json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("edits/ways.toml"),
        "{}",
        text(&result)
    );
    let png = call(
        &f,
        "render_topdown",
        json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500, "px": 64, "overlay": "hillshade"}),
    )
    .await;
    assert_ne!(png.is_error, Some(true), "{}", text(&png));
}

#[tokio::test]
async fn roads_list_follows_edits_made_outside_the_server() {
    use naves_core::edits::{By, ElementId, WayEdits};

    let f = start_roads(false).await;
    let whole = json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500});
    // fills the cache
    let (_, before) = list_roads(&f, whole.clone()).await;
    assert!(
        before["ways"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["origin"] == "osm")
    );

    let project = naves_core::project::Project::load(&f.proj).unwrap();
    let source = naves_export::generate::read_source(&f.proj, &project).unwrap();
    let way = source
        .extract
        .ways
        .iter()
        .find(|w| w.tags.contains_key("highway") && w.nodes.len() >= 2)
        .unwrap();
    let (node, (lat, lon)) = (way.nodes[0], way.points[0]);
    let mut edits = WayEdits::default();
    edits
        .move_node(
            ElementId::Osm(node),
            lat + 0.0001,
            lon,
            Some((lat, lon)),
            By::Ai,
        )
        .unwrap();
    let a = edits.new_node(47.55, 12.975, By::Ai).unwrap();
    let b = edits.new_node(47.551, 12.976, By::Ai).unwrap();
    let tags = [("highway".to_string(), "track".to_string())].into();
    let drawn = edits.add_way(tags, vec![a, b], By::Ai).unwrap();
    edits.save(&f.proj).unwrap();

    let (result, after) = list_roads(&f, whole.clone()).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let ways = after["ways"].as_array().unwrap();
    let way_id = way.id.to_string();
    let edited = ways.iter().find(|w| w["id"] == way_id.as_str()).unwrap();
    assert_eq!(edited["origin"], "edited", "{edited}");
    let drawn_id = drawn.to_string();
    let new = ways.iter().find(|w| w["id"] == drawn_id.as_str()).unwrap();
    assert!(new["id"].as_str().unwrap().starts_with('u'), "{new}");
    assert_eq!(new["origin"], "new", "{new}");

    std::fs::write(f.proj.join("edits/ways.toml"), "not toml").unwrap();
    let (result, _) = list_roads(&f, whole).await;
    assert_eq!(result.is_error, Some(true));
    let message = text(&result);
    assert_eq!(message.matches("edits/ways.toml").count(), 1, "{message}");
}

// --- road edits ----------------------------------------------------------------------------------------------------

async fn all_roads(f: &Fixture) -> Vec<Value> {
    let whole = json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500});
    let (result, all) = list_roads(f, whole).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    all.get("ways").unwrap().as_array().unwrap().clone()
}

fn way_edits(f: &Fixture) -> naves_core::edits::WayEdits {
    naves_core::edits::WayEdits::load(&f.proj).unwrap()
}

fn track() -> Value {
    json!({"highway": "track"})
}

fn json_of(result: &CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "{}", text(result));
    serde_json::from_str(&text(result)).unwrap()
}

#[tokio::test]
async fn road_add_adds_a_way_and_writes_the_edit() {
    use naves_core::edits::{By, WayAction};

    let f = start_roads(false).await;
    let args = json!({"points": [[100, 100], [200, 150], [300, 120]], "tags": track()});
    let added = json_of(&call(&f, "road_add", args).await);
    let id = added["id"].as_str().unwrap().to_string();
    assert!(id.starts_with('u'), "{added}");
    assert_eq!(added["origin"], "new");
    assert_eq!(added["points"].as_array().unwrap().len(), 3);

    let edits = way_edits(&f);
    assert_eq!(edits.ways.len(), 1);
    let edit = &edits.ways[0];
    assert_eq!(edit.action, WayAction::Add);
    assert_eq!(edit.by, By::Ai);
    assert_eq!(edit.id.to_string(), id);
    assert_eq!(edit.tags.get("highway").map(String::as_str), Some("track"));
    assert_eq!(edit.tags.get("naves:keep").map(String::as_str), Some("yes"));

    let (_, listed) = list_roads(&f, json!({"x0": 50, "y0": 50, "x1": 350, "y1": 200})).await;
    assert!(
        listed["ways"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["id"] == id.as_str())
    );
}

#[tokio::test]
async fn road_add_joins_an_existing_node() {
    use naves_core::edits::ElementId;

    let f = start_roads(false).await;
    let ways = all_roads(&f).await;
    let points = ways[0]["points"].as_array().unwrap();
    let (x, y) = (
        points[0][0].as_f64().unwrap(),
        points[0][1].as_f64().unwrap(),
    );
    let (x2, y2) = (
        points[1][0].as_f64().unwrap(),
        points[1][1].as_f64().unwrap(),
    );
    let args = json!({"points": [[x + 0.004, y], [x2, y2 + 0.003]], "tags": track()});
    json_of(&call(&f, "road_add", args).await);
    let edits = way_edits(&f);
    let nodes = &edits.ways[0].nodes;
    assert!(matches!(nodes[0], ElementId::Osm(_)), "{nodes:?}");
    assert!(matches!(nodes[1], ElementId::Osm(_)), "{nodes:?}");
    assert!(edits.nodes.is_empty(), "{:?}", edits.nodes);
}

#[tokio::test]
async fn road_modify_changes_the_tags_and_keeps_the_line() {
    use naves_core::edits::WayAction;

    let f = start_roads(false).await;
    let before = all_roads(&f).await.remove(0);
    let id = before["id"].as_str().unwrap();
    let args = json!({"id": id, "tags": track()});
    let after = json_of(&call(&f, "road_modify", args).await);
    assert_eq!(after["points"], before["points"]);
    assert_eq!(after["origin"], "edited");
    assert_eq!(after["tags"]["highway"], "track");
    let edits = way_edits(&f);
    assert_eq!(edits.ways.len(), 1);
    assert_eq!(edits.ways[0].action, WayAction::Modify);
    assert!(edits.ways[0].base.is_some());
}

#[tokio::test]
async fn road_modify_without_changes_is_an_error() {
    let f = start_roads(false).await;
    let id = all_roads(&f).await[0]["id"].as_str().unwrap().to_string();
    let result = call(&f, "road_modify", json!({"id": id})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("nothing to change"),
        "{}",
        text(&result)
    );
    assert!(!f.proj.join("edits/ways.toml").exists());
}

#[tokio::test]
async fn road_delete_and_reset_bring_the_way_back() {
    let f = start_roads(false).await;
    let id = all_roads(&f).await[0]["id"].as_str().unwrap().to_string();
    let deleted = json_of(&call(&f, "road_delete", json!({"id": id})).await);
    assert_eq!(deleted, json!({"deleted": id}));
    assert!(all_roads(&f).await.iter().all(|w| w["id"] != id.as_str()));

    let back = json_of(&call(&f, "road_reset", json!({"id": id})).await);
    assert_eq!(back["id"], id.as_str());
    assert_eq!(back["origin"], "osm");
    assert!(all_roads(&f).await.iter().any(|w| w["id"] == id.as_str()));
    assert_eq!(way_edits(&f).ways.len(), 0);
}

#[tokio::test]
async fn road_reset_of_a_drawn_way_removes_it() {
    let f = start_roads(false).await;
    let args = json!({"points": [[100, 100], [200, 150]], "tags": track()});
    let id = json_of(&call(&f, "road_add", args).await)["id"]
        .as_str()
        .unwrap()
        .to_string();
    let removed = json_of(&call(&f, "road_reset", json!({"id": id})).await);
    assert_eq!(removed, json!({"removed": id}));
    assert_eq!(way_edits(&f).ways.len(), 0);
}

#[tokio::test]
async fn road_reset_of_an_orphaned_edit_reports_what_it_removed() {
    use naves_core::edits::{By, ElementId, WayAction, WayEdit, WayEdits};

    let f = start_roads(false).await;
    // an edit of an OpenStreetMap way that is not in the extract (the extract changed since)
    let mut edits = WayEdits::default();
    edits.ways.push(WayEdit {
        id: ElementId::Osm(987_654_321),
        action: WayAction::Modify,
        tags: [("highway".to_string(), "track".to_string())].into(),
        nodes: vec![ElementId::Osm(987_654_322), ElementId::Osm(987_654_323)],
        base: Some("0123456789abcdef".to_string()),
        by: By::Ai,
    });
    edits.save(&f.proj).unwrap();

    let removed = json_of(&call(&f, "road_reset", json!({"id": "987654321"})).await);
    assert_eq!(removed, json!({"removed": "987654321"}));
    assert_eq!(way_edits(&f).ways.len(), 0);
}

#[tokio::test]
async fn road_reset_of_a_way_with_only_moved_nodes_says_so() {
    use naves_core::edits::{By, ElementId, WayEdits};

    let f = start_roads(false).await;
    let project = naves_core::project::Project::load(&f.proj).unwrap();
    let source = naves_export::generate::read_source(&f.proj, &project).unwrap();
    let way = source
        .extract
        .ways
        .iter()
        .find(|w| w.tags.contains_key("highway") && w.nodes.len() >= 2)
        .unwrap();
    let (lat, lon) = way.points[0];
    let mut edits = WayEdits::default();
    let base = Some((lat, lon));
    edits
        .move_node(
            ElementId::Osm(way.nodes[0]),
            lat + 0.0001,
            lon,
            base,
            By::Ai,
        )
        .unwrap();
    edits.save(&f.proj).unwrap();
    let bytes = std::fs::read(f.proj.join("edits/ways.toml")).unwrap();

    let result = call(&f, "road_reset", json!({"id": way.id.to_string()})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("no edit of its own; moved nodes stay moved"),
        "{}",
        text(&result)
    );
    assert_eq!(
        std::fs::read(f.proj.join("edits/ways.toml")).unwrap(),
        bytes
    );
}

/// A stream 2 m wide crossing the map point `at` along the direction `dir`, which the road tools must not touch: it is
/// written as an edit, so the build reads it as water under whatever bridge crosses it.
fn stream_under(f: &Fixture, at: (f64, f64), dir: (f64, f64)) -> String {
    use naves_core::edits::{By, WayEdits};

    let project = naves_core::project::Project::load(&f.proj).unwrap();
    let frame = naves_core::heightmap::MapGeo::new(&project).unwrap();
    let mut edits = WayEdits::load(&f.proj).unwrap();
    let nodes: Vec<_> = [-40.0, 40.0]
        .into_iter()
        .map(|along| {
            let (lat, lon) = frame
                .to_geo(at.0 + along * dir.0, at.1 + along * dir.1)
                .unwrap();
            edits.new_node(lat, lon, By::Ai).unwrap()
        })
        .collect();
    let tags = [("waterway".to_string(), "stream".to_string())].into();
    let id = edits.add_way(tags, nodes, By::Ai).unwrap();
    edits.save(&f.proj).unwrap();
    id.to_string()
}

/// A way drawn with only a `waterway` tag, which the road tools must not touch.
fn stream_in(f: &Fixture) -> String {
    use naves_core::edits::{By, WayEdits};

    let mut edits = WayEdits::default();
    let a = edits.new_node(47.55, 12.975, By::Ai).unwrap();
    let b = edits.new_node(47.551, 12.976, By::Ai).unwrap();
    let tags = [("waterway".to_string(), "stream".to_string())].into();
    let id = edits.add_way(tags, vec![a, b], By::Ai).unwrap();
    edits.save(&f.proj).unwrap();
    id.to_string()
}

#[tokio::test]
async fn the_road_tools_refuse_ways_that_are_not_roads() {
    let f = start_roads(false).await;
    let id = stream_in(&f);
    let file = f.proj.join("edits/ways.toml");
    let bytes = std::fs::read(&file).unwrap();
    for (tool, args) in [
        ("road_modify", json!({"id": id, "tags": track()})),
        ("road_delete", json!({"id": id})),
        ("road_reset", json!({"id": id})),
    ] {
        let result = call(&f, tool, args).await;
        assert_eq!(result.is_error, Some(true), "{tool}");
        assert!(
            text(&result).contains("is not a road"),
            "{tool}: {}",
            text(&result)
        );
        assert_eq!(std::fs::read(&file).unwrap(), bytes, "{tool}");
    }
}

#[tokio::test]
async fn road_modify_changes_the_points_of_a_drawn_way() {
    let f = start_roads(false).await;
    let args = json!({"points": [[100, 100], [200, 150], [300, 120]], "tags": track()});
    let id = json_of(&call(&f, "road_add", args).await)["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(way_edits(&f).nodes.len(), 3);

    let args = json!({"id": id, "points": [[400, 400], [500, 450]]});
    let after = json_of(&call(&f, "road_modify", args).await);
    assert_eq!(after["points"], json!([[400.0, 400.0], [500.0, 450.0]]));
    assert_eq!(after["origin"], "new");
    let edits = way_edits(&f);
    assert_eq!(edits.ways.len(), 1);
    assert_eq!(edits.ways[0].nodes.len(), 2);
    // the three nodes of the old line are gone, only the two of the new one are left
    assert_eq!(edits.nodes.len(), 2, "{:?}", edits.nodes);
}

#[tokio::test]
async fn road_tools_refuse_bad_ids_and_leave_the_file() {
    let f = start_roads(false).await;
    let args = json!({"points": [[100, 100], [200, 150]], "tags": track()});
    json_of(&call(&f, "road_add", args).await);
    let ways = all_roads(&f).await;
    let deleted = ways[0]["id"].as_str().unwrap().to_string();
    let untouched = ways[1]["id"].as_str().unwrap().to_string();
    json_of(&call(&f, "road_delete", json!({"id": deleted})).await);
    let file = f.proj.join("edits/ways.toml");
    let bytes = std::fs::read(&file).unwrap();

    for id in ["u999", "0", "abc", "999999999999"] {
        for tool in ["road_modify", "road_delete", "road_reset"] {
            let args = if tool == "road_modify" {
                json!({"id": id, "tags": track()})
            } else {
                json!({"id": id})
            };
            let result = call(&f, tool, args).await;
            assert_eq!(result.is_error, Some(true), "{tool} {id}");
        }
    }
    let result = call(&f, "road_modify", json!({"id": deleted, "tags": track()})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("is deleted"), "{}", text(&result));
    let result = call(&f, "road_delete", json!({"id": deleted})).await;
    assert_eq!(result.is_error, Some(true));
    let result = call(&f, "road_reset", json!({"id": untouched})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("has no edit"), "{}", text(&result));
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
}

#[tokio::test]
async fn road_tools_name_the_limit() {
    let f = start_roads(false).await;
    let many: Vec<[f64; 2]> = (0..2001)
        .map(|i| [10.0 + f64::from(i) * 0.5, 100.0])
        .collect();
    let long = "x".repeat(256);
    let cases = [
        (json!({"points": many, "tags": track()}), "too many nodes"),
        (
            json!({"points": [[-1, 10], [20, 20]], "tags": track()}),
            "outside the map",
        ),
        (
            json!({"points": [[10, 10], [20, 20]], "tags": {"highway": long}}),
            "too long",
        ),
        (
            json!({"points": [[10, 10], [20, 20]], "tags": {"surface": "dirt"}}),
            "highway tag",
        ),
    ];
    for (args, expected) in cases {
        let result = call(&f, "road_add", args).await;
        assert_eq!(result.is_error, Some(true), "{expected}");
        assert!(
            text(&result).contains(expected),
            "{expected}: {}",
            text(&result)
        );
        assert!(!f.proj.join("edits/ways.toml").exists(), "{expected}");
    }
}

#[tokio::test]
async fn a_damaged_edit_file_stays_after_a_refused_add() {
    let f = start_roads(false).await;
    std::fs::create_dir_all(f.proj.join("edits")).unwrap();
    std::fs::write(f.proj.join("edits/ways.toml"), "not toml").unwrap();
    let args = json!({"points": [[100, 100], [200, 150]], "tags": track()});
    let result = call(&f, "road_add", args).await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("edits/ways.toml"),
        "{}",
        text(&result)
    );
    assert_eq!(
        std::fs::read(f.proj.join("edits/ways.toml")).unwrap(),
        b"not toml"
    );
}

#[tokio::test]
async fn parallel_road_adds_all_arrive() {
    let f = start_roads(false).await;
    let add = |i: u32| {
        let y = 100.0 + f64::from(i) * 50.0;
        call(
            &f,
            "road_add",
            json!({"points": [[100, y], [300, y + 10.0]], "tags": track()}),
        )
    };
    let r = tokio::join!(
        add(0),
        add(1),
        add(2),
        add(3),
        add(4),
        add(5),
        add(6),
        add(7)
    );
    let results = [r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7];
    let mut ids: Vec<String> = results
        .iter()
        .map(|r| json_of(r)["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 8);
    assert_eq!(way_edits(&f).ways.len(), 8);
}

// --- terrain and object edits --------------------------------------------------------------------------------------

fn terrain_edits(f: &Fixture) -> naves_core::edits::TerrainEdits {
    naves_core::edits::TerrainEdits::load(&f.proj).unwrap()
}

fn object_edits(f: &Fixture) -> naves_core::edits::ObjectEdits {
    naves_core::edits::ObjectEdits::load(&f.proj).unwrap()
}

async fn list_terrain(f: &Fixture, rect: Value) -> Value {
    json_of(&call(f, "terrain_list", rect).await)
}

async fn list_objects(f: &Fixture, rect: Value) -> Value {
    json_of(&call(f, "objects_list", rect).await)
}

#[tokio::test]
async fn an_agent_adds_a_pad_and_lists_it() {
    use naves_core::edits::{By, Height, ShapeKind};

    let f = start_roads(false).await;
    let args = json!({
        "kind": "pad",
        "points": [[700, 700], [760, 700], [760, 760], [700, 760]],
        "target": {"level": 610.0},
    });
    let added = json_of(&call(&f, "terrain_shape_add", args).await);
    assert_eq!(added["kind"], "pad");
    assert_eq!(added["by"], "ai");
    assert_eq!(added["stage"], "ground");
    assert_eq!(added["target"], json!({"level": 610.0}));
    assert_eq!(added["width_m"], Value::Null);
    assert_eq!(added["points"].as_array().unwrap().len(), 4);

    let listed = list_terrain(&f, json!({"x0": 650, "y0": 650, "x1": 800, "y1": 800})).await;
    assert_eq!(listed["shapes"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["shapes"][0], added);
    assert_eq!(listed["strokes"].as_array().unwrap().len(), 0);
    // a rectangle beside the pad lists nothing
    let beside = list_terrain(&f, json!({"x0": 0, "y0": 0, "x1": 300, "y1": 300})).await;
    assert_eq!(beside["shapes"].as_array().unwrap().len(), 0, "{beside}");

    let edits = terrain_edits(&f);
    assert_eq!(edits.shapes.len(), 1);
    assert_eq!(edits.shapes[0].by, By::Ai);
    assert_eq!(edits.shapes[0].kind, ShapeKind::Pad);
    assert!(
        matches!(edits.shapes[0].target, Some(Height::Level(level)) if (level - 610.0).abs() < 1e-9),
        "{:?}",
        edits.shapes[0].target
    );
    assert_eq!(edits.strokes.len(), 0);

    // a line kind needs its width, and a pad has no width
    let bad =
        json!({"kind": "terrace", "points": [[700, 700], [760, 700]], "target": {"offset": 0.5}});
    let result = call(&f, "terrain_shape_add", bad).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("width"), "{}", text(&result));
    assert_eq!(terrain_edits(&f).shapes.len(), 1, "nothing was added");
}

#[tokio::test]
async fn an_agent_stroke_is_ai() {
    use naves_core::edits::{BrushTool, By, Stage};

    let f = start_roads(false).await;
    let args = json!({
        "tool": "raise",
        "points": [[700, 700], [720, 710]],
        "radius_m": 12.0,
        "strength": 1.5,
    });
    let added = json_of(&call(&f, "terrain_stroke_add", args).await);
    assert_eq!(added["tool"], "raise");
    assert_eq!(added["by"], "ai");
    assert_eq!(added["radius_m"], 12.0);
    assert_eq!(added["strength"], 1.5);
    assert_eq!(added["stage"], "ground");

    let listed = list_terrain(&f, json!({"x0": 690, "y0": 690, "x1": 800, "y1": 800})).await;
    assert_eq!(listed["strokes"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["strokes"][0], added);

    let edits = terrain_edits(&f);
    assert_eq!(edits.strokes.len(), 1);
    assert_eq!(edits.strokes[0].by, By::Ai);
    assert_eq!(edits.strokes[0].tool, BrushTool::Raise);
    assert_eq!(edits.strokes[0].stage, Stage::Ground);

    // a smooth stroke's strength is a share, not metres
    let bad = json!({"tool": "smooth", "points": [[700, 700]], "radius_m": 4.0, "strength": 12.0});
    let result = call(&f, "terrain_stroke_add", bad).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("strength"), "{}", text(&result));
    assert_eq!(terrain_edits(&f).strokes.len(), 1, "nothing was added");
}

#[tokio::test]
async fn terrain_delete_removes_one() {
    let f = start_roads(false).await;
    let add = |y: f64| {
        call(
            &f,
            "terrain_shape_add",
            json!({
                "kind": "mound",
                "points": [[700, y], [760, y], [760, y + 60.0], [700, y + 60.0]],
                "height_m": 3.0,
                "stage": "finish",
            }),
        )
    };
    let first = json_of(&add(700.0).await)["id"].as_u64().unwrap();
    let second = json_of(&add(900.0).await)["id"].as_u64().unwrap();
    assert_eq!(terrain_edits(&f).shapes.len(), 2);

    let deleted = json_of(&call(&f, "terrain_delete", json!({"id": first})).await);
    assert_eq!(deleted, json!({"deleted": first}));
    let edits = terrain_edits(&f);
    assert_eq!(edits.shapes.len(), 1);
    assert_eq!(edits.shapes[0].id, second);
    assert_eq!(edits.shapes[0].by, naves_core::edits::By::Ai);

    let again = call(&f, "terrain_delete", json!({"id": first})).await;
    assert_eq!(again.is_error, Some(true));
    let message = text(&again);
    assert!(message.contains(&first.to_string()), "{message}");
    assert!(message.contains("unknown stroke or shape"), "{message}");
}

#[tokio::test]
async fn an_agent_changes_a_shape_and_its_stage() {
    let f = start_roads(false).await;
    let args = json!({
        "kind": "ditch",
        "points": [[700, 700], [760, 700]],
        "width_m": 2.0,
        "height_m": 0.8,
    });
    let added = json_of(&call(&f, "terrain_shape_add", args).await);
    let id = added["id"].as_u64().unwrap();
    assert_eq!(added["stage"], "ground");

    let changed = json_of(
        &call(
            &f,
            "terrain_shape_change",
            json!({"id": id, "width_m": 3.5, "stage": "finish"}),
        )
        .await,
    );
    assert_eq!(changed["id"], added["id"]);
    assert_eq!(changed["width_m"], 3.5);
    assert_eq!(changed["height_m"], 0.8, "what is left out stays");
    assert_eq!(changed["stage"], "finish");
    let edits = terrain_edits(&f);
    assert_eq!(edits.shapes.len(), 1);
    assert_eq!(edits.shapes[0].width_m, Some(3.5));

    let unknown = call(
        &f,
        "terrain_shape_change",
        json!({"id": 99, "width_m": 2.0}),
    )
    .await;
    assert_eq!(unknown.is_error, Some(true));
    assert!(
        text(&unknown).contains("unknown shape"),
        "{}",
        text(&unknown)
    );
}

// --- ground edits --------------------------------------------------------------------------------------------------

fn ground_edits(f: &Fixture) -> GroundEdits {
    GroundEdits::load(&f.proj).unwrap()
}

async fn list_ground(f: &Fixture, rect: Value) -> Value {
    json_of(&call(f, "ground_list", rect).await)
}

#[tokio::test]
async fn an_agent_paints_a_ground_stroke() {
    use naves_core::edits::{By, ClassSet, EdgeSet};

    let f = start().await;
    let args = json!({
        "points": [[700, 700], [720, 710]],
        "radius_m": 6.0,
        "class": "tarmac",
        "edge_m": 0.0,
    });
    let added = json_of(&call(&f, "ground_stroke_add", args).await);
    assert_eq!(added["by"], "ai");
    assert_eq!(added["class"], "tarmac");
    assert_eq!(added["edge_m"], 0.0);
    assert_eq!(added["radius_m"], 6.0);
    assert_eq!(added["points"], json!([[700.0, 700.0], [720.0, 710.0]]));

    let listed = list_ground(&f, json!({"x0": 690, "y0": 690, "x1": 800, "y1": 800})).await;
    assert_eq!(listed["strokes"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["strokes"][0], added);
    assert_eq!(listed["areas"].as_array().unwrap().len(), 0);
    // a rectangle beside the stroke lists nothing
    let beside = list_ground(&f, json!({"x0": 0, "y0": 0, "x1": 300, "y1": 300})).await;
    assert_eq!(beside["strokes"].as_array().unwrap().len(), 0, "{beside}");
    // the line passes 2 m beside this one, but the 6 m brush paints in it
    let near = list_ground(&f, json!({"x0": 690, "y0": 712, "x1": 800, "y1": 800})).await;
    assert_eq!(near["strokes"].as_array().unwrap().len(), 1, "{near}");
    let past = list_ground(&f, json!({"x0": 690, "y0": 717, "x1": 800, "y1": 800})).await;
    assert_eq!(past["strokes"].as_array().unwrap().len(), 0, "{past}");

    let edits = ground_edits(&f);
    assert_eq!(edits.strokes.len(), 1);
    assert_eq!(edits.strokes[0].by, By::Ai);
    assert_eq!(
        edits.strokes[0].class,
        Some(ClassSet::Class(SurfaceClass::Tarmac))
    );
    assert_eq!(edits.strokes[0].edge_m, Some(EdgeSet::Metres(0.0)));
    assert_eq!(edits.areas.len(), 0);

    // the painted class is on the map of the server, without a build
    let args = json!({"x0": 660, "y0": 660, "x1": 760, "y1": 760, "px": 100, "overlay": "surface"});
    let seen = colours(&call(&f, "render_topdown", args).await);
    assert!(
        seen.contains_key(&SurfaceClass::Tarmac.rgb()),
        "the stroke is on the ground: {seen:?}"
    );
}

#[tokio::test]
async fn an_agent_paints_a_ground_area() {
    use naves_core::edits::{By, ClassSet, EdgeSet};

    let f = start().await;
    let args = json!({
        "points": [[700, 700], [760, 700], [760, 760], [700, 760]],
        "class": "sand",
        "edge_m": "auto",
    });
    let added = json_of(&call(&f, "ground_area_add", args).await);
    assert_eq!(added["by"], "ai");
    assert_eq!(added["class"], "sand");
    assert_eq!(added["edge_m"], "auto");
    assert_eq!(added["points"].as_array().unwrap().len(), 4);

    let listed = list_ground(&f, json!({"x0": 650, "y0": 650, "x1": 800, "y1": 800})).await;
    assert_eq!(listed["areas"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["areas"][0], added);
    assert_eq!(listed["strokes"].as_array().unwrap().len(), 0);

    let edits = ground_edits(&f);
    assert_eq!(edits.areas.len(), 1);
    assert_eq!(edits.areas[0].by, By::Ai);
    assert_eq!(
        edits.areas[0].class,
        Some(ClassSet::Class(SurfaceClass::Sand))
    );
    assert_eq!(edits.areas[0].edge_m, Some(EdgeSet::Auto));

    // an outline of two points is no area
    let too_few = call(
        &f,
        "ground_area_add",
        json!({"points": [[700, 700], [760, 700]], "class": "sand"}),
    )
    .await;
    assert_eq!(too_few.is_error, Some(true));
    assert_eq!(ground_edits(&f).areas.len(), 1, "nothing was added");
}

#[tokio::test]
async fn an_agent_changes_a_ground_area() {
    use naves_core::edits::{ClassSet, EdgeSet};

    let f = start().await;
    let added = json_of(
        &call(
            &f,
            "ground_area_add",
            json!({
                "points": [[700, 700], [760, 700], [760, 760], [700, 760]],
                "class": "sand",
            }),
        )
        .await,
    );
    let id = added["id"].as_u64().unwrap();

    // the edge alone: the class stays
    let changed = json_of(&call(&f, "ground_area_change", json!({"id": id, "edge_m": 2.5})).await);
    assert_eq!(changed["id"], added["id"]);
    assert_eq!(changed["class"], "sand", "what is left out stays");
    assert_eq!(changed["edge_m"], 2.5);
    let edits = ground_edits(&f);
    assert_eq!(edits.areas[0].edge_m, Some(EdgeSet::Metres(2.5)));
    assert_eq!(
        edits.areas[0].class,
        Some(ClassSet::Class(SurfaceClass::Sand))
    );

    // the points and the class; the edge stays
    let changed = json_of(
        &call(
            &f,
            "ground_area_change",
            json!({
                "id": id,
                "points": [[700, 700], [740, 700], [740, 740]],
                "class": "auto",
            }),
        )
        .await,
    );
    assert_eq!(changed["points"].as_array().unwrap().len(), 3);
    assert_eq!(changed["class"], "auto");
    assert_eq!(changed["edge_m"], 2.5, "what is left out stays");
    let edits = ground_edits(&f);
    assert_eq!(edits.areas[0].class, Some(ClassSet::Auto));
    assert_eq!(edits.areas[0].ring.len(), 3);

    // a change of nothing is refused and writes nothing
    let before = std::fs::read_to_string(f.proj.join("edits/ground.toml")).unwrap();
    let nothing = call(&f, "ground_area_change", json!({"id": id})).await;
    assert_eq!(nothing.is_error, Some(true));
    assert!(
        text(&nothing).contains("nothing to change"),
        "{}",
        text(&nothing)
    );
    assert_eq!(
        std::fs::read_to_string(f.proj.join("edits/ground.toml")).unwrap(),
        before
    );

    let unknown = call(&f, "ground_area_change", json!({"id": 99, "edge_m": 1.0})).await;
    assert_eq!(unknown.is_error, Some(true));
    assert!(
        text(&unknown).contains("unknown area"),
        "{}",
        text(&unknown)
    );
}

#[tokio::test]
async fn ground_delete_removes_one() {
    let f = start().await;
    let area = json_of(
        &call(
            &f,
            "ground_area_add",
            json!({
                "points": [[700, 700], [760, 700], [760, 760], [700, 760]],
                "edge_m": 3.0,
            }),
        )
        .await,
    );
    let stroke = json_of(
        &call(
            &f,
            "ground_stroke_add",
            json!({"points": [[300, 300]], "radius_m": 4.0, "class": "soil"}),
        )
        .await,
    );
    let (area, stroke) = (area["id"].as_u64().unwrap(), stroke["id"].as_u64().unwrap());
    assert_eq!(
        ground_edits(&f).areas.len() + ground_edits(&f).strokes.len(),
        2
    );

    let deleted = json_of(&call(&f, "ground_delete", json!({"id": area})).await);
    assert_eq!(deleted, json!({"deleted": area}));
    let edits = ground_edits(&f);
    assert_eq!(edits.areas.len(), 0);
    assert_eq!(edits.strokes.len(), 1);
    assert_eq!(edits.strokes[0].id, stroke);

    let again = call(&f, "ground_delete", json!({"id": area})).await;
    assert_eq!(again.is_error, Some(true));
    let message = text(&again);
    assert!(message.contains(&area.to_string()), "{message}");
    assert!(message.contains("unknown stroke or area"), "{message}");
}

#[tokio::test]
async fn stroke_without_class_or_edge_is_refused() {
    let f = start().await;
    let result = call(
        &f,
        "ground_stroke_add",
        json!({"points": [[700, 700], [720, 710]], "radius_m": 6.0}),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    let message = text(&result);
    assert!(message.contains("class, edge_m or both"), "{message}");
    let edits = ground_edits(&f);
    assert_eq!(edits.strokes.len(), 0, "nothing was written");
    assert_eq!(edits.areas.len(), 0);

    // a class that is no class id names the ids
    let bad = call(
        &f,
        "ground_stroke_add",
        json!({"points": [[700, 700]], "radius_m": 6.0, "class": "asphalt"}),
    )
    .await;
    assert_eq!(bad.is_error, Some(true));
    assert!(text(&bad).contains("tarmac"), "{}", text(&bad));
    assert_eq!(ground_edits(&f).strokes.len(), 0, "nothing was written");

    // an edge beyond the widest soft edge
    let wide = call(
        &f,
        "ground_area_add",
        json!({
            "points": [[700, 700], [760, 700], [760, 760]],
            "edge_m": 40.0,
        }),
    )
    .await;
    assert_eq!(wide.is_error, Some(true));
    assert!(text(&wide).contains("edge"), "{}", text(&wide));
}

#[tokio::test]
async fn an_agent_places_a_model_found_by_search() {
    use naves_core::edits::{By, HeightMode};

    let f = start_roads(true).await;
    let found = json_of(&call(&f, "catalog_search", json!({"query": "asf1 6"})).await);
    let models = found["models"].as_array().unwrap();
    assert!(!models.is_empty(), "{found}");
    let first = &models[0];
    let path = first["path"].as_str().unwrap().to_string();
    assert!(
        path.to_lowercase().contains("asf1") && path.to_lowercase().contains('6'),
        "{first}"
    );
    assert!(
        first["group"].as_str().unwrap().starts_with("Pieces"),
        "{first}"
    );
    assert!(first["length_m"].as_f64().unwrap() > 0.0, "{first}");
    assert!(first["width_m"].as_f64().unwrap() > 0.0, "{first}");
    assert_eq!(
        first["footprint"].as_array().unwrap().len(),
        4,
        "a rectangle: {first}"
    );
    // the grey pieces of the 7 m road are listed too, in a group of their own
    let grey = json_of(&call(&f, "catalog_search", json!({"query": "asf3sakhal_25"})).await);
    assert_eq!(
        grey["models"][0]["group"], "Pieces, narrow asphalt, grey",
        "{grey}"
    );

    let placed = json_of(
        &call(
            &f,
            "model_place",
            json!({"model": path, "point": [700, 700], "yaw_deg": 45.0, "scale": 1.5}),
        )
        .await,
    );
    assert_eq!(placed["model"], path.as_str());
    assert_eq!(placed["yaw_deg"], 45.0);
    assert_eq!(placed["scale"], 1.5);
    assert_eq!(placed["by"], "ai");
    assert_eq!(placed["height"], "ground");

    let edits = object_edits(&f);
    assert_eq!(edits.models.len(), 1);
    assert_eq!(edits.models[0].by, By::Ai);
    assert_eq!(edits.models[0].model, path);
    assert_eq!(edits.models[0].scale, 1.5);
    assert_eq!(edits.models[0].height, HeightMode::Ground);

    let listed = list_objects(&f, json!({"x0": 650, "y0": 650, "x1": 800, "y1": 800})).await;
    assert_eq!(listed["models"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["models"][0], placed);

    // a model 1.5 m above the ground
    let raised = json_of(
        &call(
            &f,
            "model_place",
            json!({"model": path, "point": [800, 800], "height": 1.5}),
        )
        .await,
    );
    assert_eq!(raised["height"], json!({"offset": 1.5}));
    assert_eq!(object_edits(&f).models.len(), 2);
}

#[tokio::test]
async fn a_model_can_be_pitched_and_rolled_but_a_road_part_cannot() {
    // with the fake game, so that there is a road catalogue to ask
    let f = start_roads(true).await;
    let rock = "dz\\rocks\\rock_big.p3d";
    let road = "dz\\structures\\roads\\parts\\asf1_25.p3d";
    let placed = json_of(
        &call(
            &f,
            "model_place",
            json!({"model": rock, "point": [700, 700], "pitch_deg": 10.0, "roll_deg": -20.0}),
        )
        .await,
    );
    assert_eq!(placed["pitch_deg"], 10.0);
    assert_eq!(placed["roll_deg"], -20.0);
    let id = placed["id"].clone();
    // what is left out stays
    let turned = json_of(&call(&f, "model_change", json!({"id": id, "yaw_deg": 90.0})).await);
    assert_eq!(turned["pitch_deg"], 10.0);
    assert_eq!(turned["roll_deg"], -20.0);
    let saved = object_edits(&f);
    assert_eq!(saved.models[0].pitch_deg, 10.0);
    assert_eq!(saved.models[0].roll_deg, -20.0);

    for (tool, args) in [
        (
            "model_place",
            json!({"model": road, "point": [800, 800], "pitch_deg": 5.0}),
        ),
        (
            "model_place",
            json!({"model": road, "point": [800, 800], "roll_deg": 5.0}),
        ),
        // the pitched rock cannot become a road part
        ("model_change", json!({"id": id, "model": road})),
        ("model_change", json!({"id": id, "roll_deg": 200.0})),
    ] {
        let refused = call(&f, tool, args.clone()).await;
        assert_eq!(refused.is_error, Some(true), "{tool} {args}");
        let message = text(&refused);
        let expected = if args["roll_deg"] == 200.0 {
            "roll_deg is outside"
        } else {
            "built upright"
        };
        assert!(message.contains(expected), "{tool} {args}: {message}");
    }
    assert_eq!(object_edits(&f), saved);

    // taken back to upright, it can
    let upright = json!({"id": id, "model": road, "pitch_deg": 0.0, "roll_deg": 0.0});
    let changed = json_of(&call(&f, "model_change", upright).await);
    assert_eq!(changed["pitch_deg"], 0.0);
    assert_eq!(changed["model"], road);
}

#[tokio::test]
async fn without_a_road_catalogue_only_models_of_its_folders_cannot_be_turned() {
    // no DayZ Server install, so the catalogue cannot be read
    let f = start_roads(false).await;
    let rock = "dz\\rocks\\rock_big.p3d";
    let road = "dz\\structures\\roads\\parts\\asf1_25.p3d";
    let placed = json_of(
        &call(
            &f,
            "model_place",
            json!({"model": rock, "point": [700, 700], "pitch_deg": 10.0}),
        )
        .await,
    );
    assert_eq!(placed["pitch_deg"], 10.0);
    let refused = call(
        &f,
        "model_change",
        json!({"id": placed["id"], "model": road}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    let message = text(&refused);
    assert!(message.contains("road catalogue is needed"), "{message}");
    // why it cannot be read
    assert!(message.contains("The game's models"), "{message}");
    // upright, the same change needs no catalogue
    let changed = json_of(
        &call(
            &f,
            "model_change",
            json!({"id": placed["id"], "model": road, "pitch_deg": 0.0}),
        )
        .await,
    );
    assert_eq!(changed["model"], road);
}

#[tokio::test]
async fn a_house_cannot_be_pitched_or_rolled() {
    // no DayZ Server install: a house needs no road catalogue
    let f = start_roads(false).await;
    let rock = "dz\\rocks\\rock_big.p3d";
    let house = "dz\\structures\\residential\\houses\\house_1w01.p3d";
    let turned = json!({"model": rock, "point": [700, 700], "roll_deg": 10.0});
    let turned = json_of(&call(&f, "model_place", turned).await);
    let straight = json!({"model": house, "point": [750, 700], "yaw_deg": 45.0});
    let straight = json_of(&call(&f, "model_place", straight).await);
    assert_eq!(straight["yaw_deg"], 45.0);
    let saved = object_edits(&f);
    for (tool, args) in [
        (
            "model_place",
            json!({"model": house, "point": [800, 800], "pitch_deg": 5.0}),
        ),
        (
            "model_change",
            json!({"id": straight["id"], "roll_deg": 5.0}),
        ),
        ("model_change", json!({"id": turned["id"], "model": house})),
    ] {
        let refused = call(&f, tool, args.clone()).await;
        assert_eq!(refused.is_error, Some(true), "{tool} {args}");
        let message = text(&refused);
        assert!(message.contains("a house"), "{tool} {args}: {message}");
    }
    assert_eq!(object_edits(&f), saved);
}

#[tokio::test]
async fn a_bad_model_path_is_refused_and_nothing_is_saved() {
    let f = start_roads(false).await;
    let result = call(
        &f,
        "model_place",
        json!({"model": "P:/dz/structures/x.p3d", "point": [700, 700]}),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    let message = text(&result);
    assert!(message.contains("model"), "{message}");
    assert!(message.contains("drive letter"), "{message}");
    assert!(!f.proj.join("edits/objects.toml").exists(), "{message}");

    // a point outside the map is refused too
    let outside = call(
        &f,
        "model_place",
        json!({"model": "dz\\structures\\roads\\parts\\asf1_25.p3d", "point": [-20, 700]}),
    )
    .await;
    assert_eq!(outside.is_error, Some(true));
    assert!(
        text(&outside).contains("outside the map"),
        "{}",
        text(&outside)
    );
    assert!(!f.proj.join("edits/objects.toml").exists());
}

#[tokio::test]
async fn an_agent_replaces_a_bridge_by_its_span() {
    use naves_core::edits::By;

    let f = start_roads(true).await;
    // one of the roads becomes a bridge: the build lays a span for it
    let way = all_roads(&f)
        .await
        .into_iter()
        .filter(|way| way["points"].as_array().unwrap().len() >= 3)
        .find(|way| {
            let tags: std::collections::BTreeMap<String, String> =
                serde_json::from_value(way["tags"].clone()).unwrap();
            matches!(
                naves_core::features::classify(&tags),
                Some(naves_core::features::FeatureKind::Road { bridge: false, .. })
            )
        })
        .expect("a road with three nodes");
    let id = way["id"].as_str().unwrap().to_string();
    let mut tags = way["tags"].clone();
    tags["bridge"] = json!("yes");
    tags["layer"] = json!("1");
    json_of(&call(&f, "road_modify", json!({"id": id, "tags": tags})).await);
    // a road crossing under the middle of the bridge: a bridge over a road is built as a panel grid, which is the
    // span a bridge of plain road on an embankment is not
    let line: Vec<(f64, f64)> = serde_json::from_value(way["points"].clone()).unwrap();
    let half = line.len() / 2;
    let at = line[half];
    let (dx, dy) = match (line.get(half.wrapping_sub(1)), line.get(half + 1)) {
        (Some(before), Some(after)) => (after.0 - before.0, after.1 - before.1),
        _ => (0.0, 1.0),
    };
    let length = dx.hypot(dy);
    let (ax, ay) = (-dy / length, dx / length);
    let below = json!({
        "points": [[at.0 - 40.0 * ax, at.1 - 40.0 * ay], [at.0 + 40.0 * ax, at.1 + 40.0 * ay]],
        "tags": track(),
    });
    json_of(&call(&f, "road_add", below).await);
    // and a stream under the same crossing: water keeps a bridge whatever its height (a bridge with nothing
    // underneath it is plain road, see `naves_core::bridgekind::LEVEL_MAX_M`), which the real ground here is
    stream_under(&f, at, (ax, ay));
    // the build the spans come from
    json_of(&call(&f, "roads_stats", json!({})).await);

    let listed = list_objects(&f, WHOLE()).await;
    let spans = listed["spans"].as_array().unwrap();
    assert!(!spans.is_empty(), "{listed}");
    let span = spans[0].clone();
    assert!(span["id"].is_string(), "{span}");
    assert!(
        span["at"][0].is_number() && span["at"][1].is_number(),
        "{span}"
    );
    assert!(!span["ways"].as_array().unwrap().is_empty(), "{span}");
    assert!(span["length"].as_f64().unwrap() > 0.0, "{span}");

    let path = json_of(&call(&f, "catalog_search", json!({"query": "bridge"})).await)["models"][0]
        ["path"]
        .as_str()
        .unwrap()
        .to_string();
    let span_id = span["id"].as_str().unwrap().to_string();
    let replaced = json_of(
        &call(
            &f,
            "bridge_replace",
            json!({"span": span_id, "model": path, "offset_m": 0.2}),
        )
        .await,
    );
    assert_eq!(replaced["model"], path.as_str());
    assert_eq!(replaced["span"], span_id.as_str());

    let edits = object_edits(&f);
    assert_eq!(edits.bridges.len(), 1);
    assert_eq!(edits.bridges[0].by, By::Ai);
    assert_eq!(edits.bridges[0].model, path);
    assert!((edits.bridges[0].offset_m - 0.2).abs() < 1e-9);
    assert_eq!(
        edits.bridges[0].ways.len(),
        span["ways"].as_array().unwrap().len()
    );

    // the list shows the replacement beside the span, without a scale: the model stands at its own size
    let listed = list_objects(&f, WHOLE()).await;
    assert_eq!(listed["bridges"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["bridges"][0]["model"], path.as_str());
    assert!(listed["bridges"][0].get("scale").is_none(), "{listed}");

    // a span that is not in the last build is an error that names it
    let unknown = call(
        &f,
        "bridge_replace",
        json!({"span": "no such span", "model": path}),
    )
    .await;
    assert_eq!(unknown.is_error, Some(true));
    assert!(
        text(&unknown).contains("no such span"),
        "{}",
        text(&unknown)
    );
    assert_eq!(object_edits(&f).bridges.len(), 1);
}

/// The objects of the build the server makes for this project, made here the same way: a build is deterministic,
/// so these are the ids the server's build hands out.
fn built_objects(f: &Fixture) -> Vec<naves_core::objects::PlacedObject> {
    use naves_export::generate::{Stages, generate_from, read_source};

    let project = naves_core::project::Project::load(&f.proj).unwrap();
    let source = read_source(&f.proj, &project).unwrap();
    let generated = generate_from(
        &f.proj,
        &project,
        &f.fakes.tools(),
        Stages::DEFAULT,
        Some(source),
        &|_| {},
    )
    .unwrap();
    generated.objects
}

#[tokio::test]
async fn an_agent_edits_a_generated_object() {
    use naves_core::edits::{By, ObjectAction};

    let f = start_roads(true).await;
    // the build the objects come from
    json_of(&call(&f, "roads_stats", json!({})).await);
    let objects = built_objects(&f);
    let placed = objects
        .iter()
        .find(|object| object.id.is_some())
        .expect("the build places objects");
    let object = placed.id.clone().unwrap();
    let to = [placed.x + 5.0, placed.y + 5.0];
    let args = json!({
        "object": object.to_string(),
        "action": "moved",
        "point": to,
        "yaw_deg": 90.0,
    });
    let moved = json_of(&call(&f, "object_edit", args).await);
    assert_eq!(moved["object"], object.to_string());
    assert_eq!(moved["action"]["kind"], "moved");
    assert_eq!(moved["action"]["yaw_deg"], 90.0);
    assert_eq!(moved["model"], placed.model.as_str());
    assert_eq!(moved["by"], "ai");

    let edits = object_edits(&f);
    assert_eq!(edits.objects.len(), 1);
    assert_eq!(edits.objects[0].by, By::Ai);
    assert_eq!(edits.objects[0].object, object);
    assert_eq!(edits.objects[0].generated_model, placed.model);
    assert!(matches!(edits.objects[0].edit, ObjectAction::Moved { .. }));

    // deleting is the same entry, back at what the build made
    let deleted = json_of(
        &call(
            &f,
            "object_edit",
            json!({"object": object.to_string(), "action": "deleted"}),
        )
        .await,
    );
    assert_eq!(deleted["action"]["kind"], "deleted");
    let edits = object_edits(&f);
    assert_eq!(edits.objects.len(), 1, "one entry per object");
    assert_eq!(edits.objects[0].id, moved["id"].as_u64().unwrap());
    assert_eq!(edits.objects[0].edit, ObjectAction::Deleted);

    // an object of the last build is needed
    let unknown = call(
        &f,
        "object_edit",
        json!({"object": "road/no such stretch/9", "action": "deleted"}),
    )
    .await;
    assert_eq!(unknown.is_error, Some(true));
    assert!(
        text(&unknown).contains("road/no such stretch/9"),
        "{}",
        text(&unknown)
    );
    // and an action needs what it needs
    let no_point = call(
        &f,
        "object_edit",
        json!({"object": object.to_string(), "action": "moved"}),
    )
    .await;
    assert_eq!(no_point.is_error, Some(true));
    assert!(text(&no_point).contains("point"), "{}", text(&no_point));
}

/// A second move without `yaw_deg` keeps the turn of the first: the server does not build again after an edit, so
/// the object it has still faces as before the turn.
#[tokio::test]
async fn a_second_move_of_an_object_keeps_the_turn_of_the_first() {
    let f = start_roads(true).await;
    json_of(&call(&f, "roads_stats", json!({})).await);
    let placed = built_objects(&f)
        .into_iter()
        .find(|object| object.id.is_some() && object.x < 1400.0 && object.y < 1400.0)
        .expect("the build places objects");
    let object = placed.id.clone().unwrap();
    let first = json!({
        "object": object.to_string(),
        "action": "moved",
        "point": [placed.x + 5.0, placed.y],
        "yaw_deg": 30.0,
    });
    json_of(&call(&f, "object_edit", first).await);
    let second = json!({
        "object": object.to_string(),
        "action": "moved",
        "point": [placed.x + 10.0, placed.y],
    });
    let moved = json_of(&call(&f, "object_edit", second).await);
    assert_eq!(moved["action"]["yaw_deg"], 30.0);
}

/// A second edit of a moved object keeps the place the build made it at: pinned to the moved place, more than 25 m
/// away, the edit would not find its object any more.
#[tokio::test]
async fn a_second_edit_of_a_moved_object_keeps_the_place_of_the_first() {
    let f = start_roads(true).await;
    json_of(&call(&f, "roads_stats", json!({})).await);
    let placed = built_objects(&f)
        .into_iter()
        .find(|object| object.id.is_some() && object.x < 1400.0 && object.y < 1400.0)
        .expect("the build places objects");
    let object = placed.id.clone().unwrap();
    let edit =
        |x: f64, y: f64| json!({"object": object.to_string(), "action": "moved", "point": [x, y]});
    json_of(&call(&f, "object_edit", edit(placed.x + 30.0, placed.y)).await);
    let first = object_edits(&f).objects[0].clone();
    // the build the second edit takes its object from has it at the moved place: a changed project makes the server
    // build again, as a new session would
    let mut project = naves_core::project::Project::load(&f.proj).unwrap();
    project.name.push_str(" again");
    project.save(&f.proj).unwrap();
    json_of(&call(&f, "roads_stats", json!({})).await);
    let second = (placed.x + 30.0, placed.y + 10.0);
    json_of(&call(&f, "object_edit", edit(second.0, second.1)).await);

    let edits = object_edits(&f);
    assert_eq!(edits.objects.len(), 1, "one entry per object");
    let entry = &edits.objects[0];
    assert_eq!(entry.generated_model, first.generated_model);
    assert_eq!(entry.generated_at, first.generated_at);
    assert!((entry.generated_yaw_deg - first.generated_yaw_deg).abs() < 1e-9);
    // the next build still finds the object: it stands once, where the second edit puts it
    let found: Vec<_> = built_objects(&f)
        .into_iter()
        .filter(|o| o.id.as_ref() == Some(&object))
        .collect();
    assert_eq!(found.len(), 1);
    assert!(
        (found[0].x - second.0).hypot(found[0].y - second.1) < 0.05,
        "{found:?}"
    );
    let findings = json_of(&call(&f, "validation_list", json!({"rule": "orphaned_edit"})).await);
    assert_eq!(findings["violations"], json!([]));
}

#[tokio::test]
async fn an_agent_deletes_an_object_with_the_earthwork_of_it() {
    use naves_core::edits::{Attached, By, Height, NewShape, ShapeKind, Stage};

    let f = start_roads(false).await;
    let placed = json_of(
        &call(
            &f,
            "model_place",
            json!({"model": "dz\\structures\\roads\\parts\\asf1_25.p3d", "point": [700, 700]}),
        )
        .await,
    );
    let id = placed["id"].as_u64().unwrap();
    // the earthwork the build makes for it: a shape attached to the model, written by hand
    let mut terrain = terrain_edits(&f);
    terrain
        .add_shape(NewShape {
            kind: ShapeKind::Pad,
            ring: vec![
                (47.55, 12.97),
                (47.551, 12.97),
                (47.551, 12.971),
                (47.55, 12.971),
            ],
            line: Vec::new(),
            width_m: None,
            target: Some(Height::Offset(0.0)),
            from: None,
            to: None,
            height_m: None,
            blend_m: 4.0,
            stage: Stage::Ground,
            attached: Some(Attached::Model(id)),
            by: By::User,
        })
        .unwrap();
    terrain.save(&f.proj).unwrap();
    assert_eq!(terrain_edits(&f).shapes.len(), 1);

    let deleted = json_of(&call(&f, "object_delete", json!({"id": id})).await);
    assert_eq!(deleted, json!({"deleted": id}));
    assert_eq!(object_edits(&f).models.len(), 0);
    assert_eq!(
        terrain_edits(&f).shapes.len(),
        0,
        "its earthwork went with it"
    );

    let again = call(&f, "object_delete", json!({"id": id})).await;
    assert_eq!(again.is_error, Some(true));
    assert!(text(&again).contains("unknown model"), "{}", text(&again));
}

/// A building is wanted without a build: no building is placed while the stage is off, so the id needs no object of
/// the last build. `objects_list` shows the wish and `object_delete` takes it back.
#[tokio::test]
async fn a_building_is_wanted_and_unwanted_again() {
    let f = start_roads(false).await;
    let object = "building/way/1234/0";
    let wanted = json_of(
        &call(
            &f,
            "object_edit",
            json!({"object": object, "action": "wanted"}),
        )
        .await,
    );
    assert_eq!(wanted["object"], object);
    assert_eq!(wanted["action"], json!({"kind": "wanted"}));
    assert_eq!(wanted["by"], "ai");
    let id = wanted["id"].as_u64().unwrap();
    assert_eq!(object_edits(&f).wanted.len(), 1);

    // the list shows it, wherever the rectangle is: a wish has no place
    let listed = list_objects(&f, json!({"x0": 0, "y0": 0, "x1": 1, "y1": 1})).await;
    assert_eq!(listed["wanted"], json!([wanted.clone()]), "{listed}");

    // an id that is no building is refused
    let refused = call(
        &f,
        "object_edit",
        json!({"object": "road/123:1-5/4", "action": "wanted"}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text(&refused).contains("is not a building"),
        "{}",
        text(&refused)
    );

    // deleting the entry takes the wish back
    let deleted = json_of(&call(&f, "object_delete", json!({"id": id})).await);
    assert_eq!(deleted, json!({"deleted": id}));
    assert_eq!(object_edits(&f).wanted, Vec::new());
    let listed = list_objects(&f, WHOLE()).await;
    assert_eq!(listed["wanted"], json!([]));
}

#[tokio::test]
async fn objects_list_says_to_build_the_roads_without_a_build() {
    let f = start_roads(false).await;
    let listed = list_objects(&f, WHOLE()).await;
    assert_eq!(listed["spans"], json!([]));
    assert_eq!(listed["note"], "build the roads to list the bridges");
    assert_eq!(listed["models"], json!([]));
}

/// Places one road piece at the map point `point` through the server.
async fn place_a_piece(f: &Fixture, point: Value) -> Value {
    let args = json!({"model": "dz\\structures\\roads\\parts\\asf1_25.p3d", "point": point});
    json_of(&call(f, "model_place", args).await)
}

/// Adds a pad of 60 m at the map point `(x, 700)` through the server.
async fn add_a_pad(f: &Fixture, x: f64) -> Value {
    let args = json!({
        "kind": "pad",
        "points": [[x, 700.0], [x + 60.0, 700.0], [x + 60.0, 760.0], [x, 760.0]],
        "target": {"level": 610.0},
    });
    json_of(&call(f, "terrain_shape_add", args).await)
}

#[tokio::test]
async fn an_outside_object_edit_is_not_overwritten() {
    use naves_core::edits::{By, HeightMode, NewModel};

    let f = start_roads(false).await;
    let first = place_a_piece(&f, json!([700, 700])).await;
    assert_eq!(object_edits(&f).models.len(), 1);

    // the editor places a piece while the server holds the source it read for the first one
    let mut outside = object_edits(&f);
    let second = outside
        .add_model(NewModel {
            model: "dz\\structures\\roads\\parts\\asf3_6.p3d".to_string(),
            at: (47.552, 12.977),
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            scale: 1.0,
            height: HeightMode::Ground,
            earthwork: None,
            by: By::User,
        })
        .unwrap();
    outside.save(&f.proj).unwrap();

    let third = place_a_piece(&f, json!([1100, 1100])).await;
    let edits = object_edits(&f);
    assert_eq!(edits.models.len(), 3, "{:?}", edits.models);
    assert_eq!(edits.models[0].id, first["id"].as_u64().unwrap());
    assert_eq!(edits.models[2].id, third["id"].as_u64().unwrap());
    assert!(
        edits
            .models
            .iter()
            .any(|m| m.id == second && m.by == By::User),
        "the piece of the editor is still there: {:?}",
        edits.models
    );
    let ids: std::collections::BTreeSet<u64> = edits.models.iter().map(|m| m.id).collect();
    assert_eq!(
        ids.len(),
        3,
        "each piece has its own id: {:?}",
        edits.models
    );
}

#[tokio::test]
async fn an_outside_terrain_edit_is_not_overwritten() {
    use naves_core::edits::{By, NewShape, ShapeKind, Stage};

    let f = start_roads(false).await;
    let first = add_a_pad(&f, 700.0).await;
    assert_eq!(terrain_edits(&f).shapes.len(), 1);

    // the editor adds a mound while the server holds the source it read for the pad
    let mut outside = terrain_edits(&f);
    let second = outside
        .add_shape(NewShape {
            kind: ShapeKind::Mound,
            ring: vec![
                (47.552, 12.977),
                (47.5525, 12.977),
                (47.5525, 12.9775),
                (47.552, 12.9775),
            ],
            line: Vec::new(),
            width_m: None,
            target: None,
            from: None,
            to: None,
            height_m: Some(2.0),
            blend_m: 4.0,
            stage: Stage::Ground,
            attached: None,
            by: By::User,
        })
        .unwrap();
    outside.save(&f.proj).unwrap();

    let third = add_a_pad(&f, 1100.0).await;
    let edits = terrain_edits(&f);
    assert_eq!(edits.shapes.len(), 3, "{:?}", edits.shapes);
    assert_eq!(edits.shapes[0].id, first["id"].as_u64().unwrap());
    assert_eq!(edits.shapes[2].id, third["id"].as_u64().unwrap());
    assert!(
        edits
            .shapes
            .iter()
            .any(|s| s.id == second && s.by == By::User),
        "the mound of the editor is still there: {:?}",
        edits.shapes
    );
    let ids: std::collections::BTreeSet<u64> = edits.shapes.iter().map(|s| s.id).collect();
    assert_eq!(
        ids.len(),
        3,
        "each shape has its own id: {:?}",
        edits.shapes
    );
}

#[tokio::test]
async fn a_catalog_search_needs_the_game_s_models() {
    let f = start_roads(false).await;
    let result = call(&f, "catalog_search", json!({"query": "asf1"})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("Steam"), "{}", text(&result));

    // an empty query lists the first models, and the limit is at most 50
    let f = start_roads(true).await;
    let all = json_of(&call(&f, "catalog_search", json!({"query": "", "limit": 500})).await);
    assert_eq!(all["models"].as_array().unwrap().len(), 50);
    assert_eq!(all["more"], true);
    let paths: Vec<&str> = all["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["path"].as_str().unwrap())
        .collect();
    let mut sorted = paths.clone();
    sorted.sort_unstable();
    assert_eq!(paths, sorted, "sorted by path");
    let zero = call(&f, "catalog_search", json!({"query": "", "limit": 0})).await;
    assert_eq!(zero.is_error, Some(true));
}

fn total_km(stats: &Value) -> f64 {
    stats["km_by_family"]
        .as_object()
        .unwrap()
        .values()
        .map(|v| v.as_f64().unwrap())
        .sum()
}

#[tokio::test]
async fn roads_follow_an_edit() {
    let f = start_roads(true).await;
    let before = json_of(&call(&f, "roads_stats", json!({})).await);
    // only tracks make kilometres of road here; the one with the most points
    let ways = all_roads(&f).await;
    let longest = ways
        .iter()
        .filter(|w| w["tags"]["highway"] == "track")
        .max_by_key(|w| w["points"].as_array().unwrap().len())
        .unwrap();
    let id = longest["id"].as_str().unwrap();
    json_of(&call(&f, "road_delete", json!({"id": id})).await);
    let after = json_of(&call(&f, "roads_stats", json!({})).await);
    assert!(
        total_km(&after) < total_km(&before),
        "{} vs {}",
        total_km(&after),
        total_km(&before)
    );
}

#[tokio::test]
async fn the_server_explains_itself() {
    let f = start().await;
    let info = f.client.peer_info().unwrap();
    let text = info.instructions.clone().unwrap();
    for word in [
        "map metres",
        "south-west",
        "render_topdown",
        "roads_list",
        "build",
    ] {
        assert!(text.contains(word), "{word}: {text}");
    }
    // the instructions are short now; the guide has the rest
    assert!(text.contains("Call the tool `guide` first"), "{text}");
    assert!(info.capabilities.tools.is_some());
}

#[tokio::test]
async fn the_standalone_server_has_no_view_tools() {
    let f = start().await;
    let names: Vec<String> = f
        .client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    assert!(!names.iter().any(|n| n == "view_get" || n == "view_go"));
}

// --- the project's OSM copy ----------------------------------------------------------------------------------------

/// Adds `count` tracks to the extract of a [`start_roads`] project (two nodes each, inside the map).
fn add_tracks_to_extract(f: &Fixture, count: i64) {
    use naves_core::osmdata::read_copy;
    use naves_formats::osm::{Node, Way};
    let path = f.proj.join("osm/roads.osm.pbf");
    let (mut data, header) = read_copy(&path).unwrap();
    for i in 0..count {
        let (a, b) = (9_000_000 + 2 * i, 9_000_001 + 2 * i);
        #[expect(clippy::cast_precision_loss, reason = "a small test counter")]
        let lat = 47.545 + 0.00001 * i as f64;
        for (id, lon) in [(a, 12.970), (b, 12.971)] {
            data.nodes.insert(
                id,
                Node {
                    id,
                    lat,
                    lon,
                    tags: std::collections::BTreeMap::new(),
                },
            );
        }
        data.ways.insert(
            9_100_000 + i,
            Way {
                id: 9_100_000 + i,
                nodes: vec![a, b],
                tags: [("highway".to_string(), "track".to_string())].into(),
            },
        );
    }
    naves_formats::osm_pbf::write_pbf(&data, &header, std::fs::File::create(path).unwrap())
        .unwrap();
}

async fn kind_counts(f: &Fixture) -> Value {
    let result = call(f, "osm_kinds", json!({})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    json_of(&result)
}

const WHOLE: fn() -> Value = || json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500});

#[tokio::test]
async fn osm_kinds_lists_counts() {
    let f = start_roads(false).await;
    let counts = kind_counts(&f).await;
    let object = counts.as_object().unwrap();
    assert!(object["road"].as_u64().unwrap() > 0, "{counts}");
    assert!(object.values().all(|v| v.as_u64().unwrap() > 0), "{counts}");
}

#[tokio::test]
async fn osm_kinds_without_a_copy_says_to_import() {
    let f = start().await;
    let result = call(&f, "osm_kinds", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("osm_import"), "{}", text(&result));
}

#[tokio::test]
async fn osm_features_pages() {
    let f = start_roads(false).await;
    add_tracks_to_extract(&f, 450);
    let result = call(&f, "osm_import", json!({"refresh": true})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let mut seen = std::collections::BTreeSet::new();
    let mut more = true;
    let mut pages = 0;
    while more {
        let mut args = WHOLE();
        args["kind"] = json!("road");
        args["page"] = json!(pages);
        let result = call(&f, "osm_features", args).await;
        assert_ne!(result.is_error, Some(true), "{}", text(&result));
        let value = json_of(&result);
        assert_eq!(value["page"], pages);
        let features = value["features"].as_array().unwrap();
        assert!(features.len() <= 200);
        for feature in features {
            let id = feature["id"].as_str().unwrap();
            assert!(id.starts_with('w'), "{feature}");
            assert!(feature["tags"]["highway"].is_string(), "{feature}");
            assert!(
                feature["points"].as_array().unwrap().len() >= 2,
                "{feature}"
            );
            assert!(seen.insert(id.to_string()), "{id} twice");
        }
        more = value["more"].as_bool().unwrap();
        assert!(more || features.len() <= 200);
        pages += 1;
        assert!(pages < 20);
    }
    assert!(pages >= 3, "450 tracks fill three pages: {pages}");
    assert!(seen.len() >= 450);
    // beyond the last page: nothing, and no more
    let mut args = WHOLE();
    args["kind"] = json!("road");
    args["page"] = json!(50);
    let past = json_of(&call(&f, "osm_features", args).await);
    assert_eq!(past["features"], json!([]));
    assert_eq!(past["more"], false);
}

#[tokio::test]
async fn osm_features_takes_a_rectangle() {
    let f = start_roads(false).await;
    let mut all = WHOLE();
    all["kind"] = json!("road");
    let whole = json_of(&call(&f, "osm_features", all).await);
    let mut corner = json!({"x0": 0, "y0": 0, "x1": 200, "y1": 200, "kind": "road"});
    let part = json_of(&call(&f, "osm_features", corner.clone()).await);
    assert!(
        part["features"].as_array().unwrap().len() < whole["features"].as_array().unwrap().len()
    );
    for bad in [
        json!({"x0": 5, "y0": 0, "x1": 5, "y1": 10}),
        json!({"x0": 9000, "y0": 9000, "x1": 9100, "y1": 9100}),
        json!({"x0": -300, "y0": -300, "x1": -100, "y1": -100}),
    ] {
        corner = bad;
        corner["kind"] = json!("road");
        let result = call(&f, "osm_features", corner.clone()).await;
        assert_eq!(result.is_error, Some(true), "{corner}");
    }
}

#[tokio::test]
async fn osm_features_refuses_bounds_that_are_not_ordered() {
    let f = start_roads(false).await;
    for bad in [
        json!({"x0": 10, "y0": 0, "x1": 5, "y1": 10, "kind": "road"}),
        json!({"x0": 0, "y0": 10, "x1": 5, "y1": 10, "kind": "road"}),
    ] {
        let result = call(&f, "osm_features", bad.clone()).await;
        assert_eq!(result.is_error, Some(true), "{bad}");
        assert!(text(&result).contains("x0 < x1"), "{}", text(&result));
    }
}

#[tokio::test]
async fn osm_features_without_a_copy_says_to_import_with_the_command_too() {
    let f = start().await;
    let mut args = WHOLE();
    args["kind"] = json!("road");
    let result = call(&f, "osm_features", args).await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("naves osm import"),
        "{}",
        text(&result)
    );
}

#[tokio::test]
async fn an_error_that_names_the_command_names_the_tool_too() {
    // the project lists an extract but has no copy: the build says which command, and that the tool does it too
    let f = start_with(false).await;
    let result = call(&f, "osm_kinds", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    let message = text(&result);
    assert!(
        message.contains("naves osm import") && message.contains("osm_import tool"),
        "{message}"
    );
}

#[tokio::test]
async fn osm_features_unknown_kind_is_an_error() {
    let f = start_roads(false).await;
    let mut args = WHOLE();
    args["kind"] = json!("spaceport");
    let result = call(&f, "osm_features", args).await;
    assert_eq!(result.is_error, Some(true));
    let message = text(&result);
    assert!(
        message.contains("spaceport") && message.contains("building"),
        "{message}"
    );
}

#[tokio::test]
async fn osm_import_tool_runs() {
    let f = start_with(true).await;
    let up_to_date = json_of(&call(&f, "osm_import", json!({})).await);
    assert_eq!(up_to_date["outcome"], "up_to_date", "{up_to_date}");
    assert_eq!(up_to_date["nodes"], 0);
    let refreshed = json_of(&call(&f, "osm_import", json!({"refresh": true})).await);
    assert_eq!(refreshed["outcome"], "refreshed", "{refreshed}");
    assert!(refreshed["nodes"].as_u64().unwrap() > 0, "{refreshed}");
    assert_eq!(refreshed["changed_edits"], json!([]));
    assert_eq!(refreshed["warnings"], json!([]));
    // without extracts there is nothing to import
    let none = start().await;
    let result = call(&none, "osm_import", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("sources"), "{}", text(&result));
}

#[tokio::test]
async fn osm_import_refreshes_roads_list() {
    let f = start_roads(false).await;
    let (_, before) = list_roads(&f, WHOLE()).await;
    add_tracks_to_extract(&f, 1);
    // the server still has the old copy
    let (_, same) = list_roads(&f, WHOLE()).await;
    assert_eq!(same, before);
    let result = call(&f, "osm_import", json!({"refresh": true})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let (_, after) = list_roads(&f, WHOLE()).await;
    assert_eq!(
        after["ways"].as_array().unwrap().len(),
        before["ways"].as_array().unwrap().len() + 1
    );
}

#[tokio::test]
async fn cli_import_while_server_runs_is_seen() {
    let f = start_roads(false).await;
    let before = kind_counts(&f).await["road"].as_u64().unwrap();
    let (_, roads_before) = list_roads(&f, WHOLE()).await;
    add_tracks_to_extract(&f, 1);
    let home = f.proj.parent().unwrap();
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_naves"))
        .args(["osm", "import", "--refresh"])
        .arg(&f.proj)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("PATH", home.join("no-bin"))
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(kind_counts(&f).await["road"].as_u64().unwrap(), before + 1);
    let (_, roads_after) = list_roads(&f, WHOLE()).await;
    assert_eq!(
        roads_after["ways"].as_array().unwrap().len(),
        roads_before["ways"].as_array().unwrap().len() + 1
    );
}

#[tokio::test]
async fn validation_list_does_not_know_the_build_only_rules() {
    let f = start_roads(true).await;
    let result = call(&f, "validation_list", json!({"rule": "osm_source_changed"})).await;
    assert_eq!(result.is_error, Some(true));
    let message = text(&result);
    assert!(!message.contains("osm_sources_changed"), "{message}");
    assert!(message.contains("road_gap"), "{message}");
}

/// Packs `files` (path inside the archive, bytes) with `prefix` to `root/<pbo>`.
fn pack(root: &Path, pbo: &str, prefix: &str, files: &[(&str, Vec<u8>)]) {
    use dayzmake_core::pbo::{PBO, PackOptions};

    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("$PBOPREFIX$"), prefix).unwrap();
    for (name, bytes) in files {
        let path = tree.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let mut warnings = dayzmake_core::warning::Warnings::new();
    let packed =
        PBO::from_directory(tree.path(), &PackOptions::pack(), None, &mut warnings).unwrap();
    let mut bytes = Vec::new();
    packed.write(&mut bytes).unwrap();
    let path = root.join(pbo);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// An MLOD model of a 4 m by 6 m by 2 m box.
fn box_model() -> Vec<u8> {
    use dayzmake_core::p3d::{Face, LOD, P3D, Point, Vertex};

    let point = |x: f32, y: f32, z: f32| {
        let mut point = Point::new();
        point.coords = (x, y, z);
        point
    };
    let mut lod = LOD::new(1.0);
    lod.points = vec![
        point(0.0, 0.0, 0.0),
        point(4.0, 2.0, 6.0),
        point(4.0, 0.0, 0.0),
    ];
    lod.face_normals = vec![(0.0, 1.0, 0.0)];
    let mut face = Face::new();
    for index in 0..3 {
        let mut vertex = Vertex::new();
        vertex.point_index = index;
        face.vertices.push(vertex);
    }
    lod.faces = vec![face];
    let mut p3d = P3D::new(0x101);
    p3d.lods.push(lod);
    p3d.lods.push(LOD::new(1.0e13));
    let mut bytes = Vec::new();
    p3d.write(&mut bytes).unwrap();
    bytes
}

/// Chooses a folder mod `name` with one model below the mods folder of the person's settings; returns the path of
/// the model.
fn folder_mod(f: &Fixture, name: &str) -> String {
    let home = f.fakes.root.parent().unwrap();
    let mods = home.join("mods");
    let config =
        format!("class CfgPatches {{ class {name}_addon {{ requiredAddons[] = {{}}; }}; }};\n");
    pack(
        &mods.join(name),
        "addons/content.pbo",
        &format!("{name}_data"),
        &[
            ("tent.p3d", box_model()),
            ("config.cpp", config.into_bytes()),
        ],
    );
    let settings = home.join(".config/naves");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(
        settings.join("settings.toml"),
        format!("[models]\nmods_path = \"{}\"\n", mods.display()),
    )
    .unwrap();
    let mut project = naves_core::project::Project::load(&f.proj).unwrap();
    project.mods.push(naves_core::project::ModRef {
        workshop_id: None,
        name: name.to_string(),
        folder: Some(name.to_string()),
    });
    project.save(&f.proj).unwrap();
    format!("{name}_data\\tent.p3d")
}

#[tokio::test]
async fn a_build_takes_a_folder_mod_from_the_mods_folder_of_the_settings() {
    let f = start().await;
    let tent = folder_mod(&f, "camping");
    let placed = call(
        &f,
        "model_place",
        json!({"model": tent, "point": [700, 700]}),
    )
    .await;
    assert_ne!(placed.is_error, Some(true), "{}", text(&placed));
    let out = json_of(&call(&f, "build", json!({})).await);
    assert_eq!(
        out["mods"],
        json!(["players need the mod camping (folder camping)"]),
        "{out}"
    );
}

/// Calls `catalog_search` until nothing is said to be still read.
async fn search_models(f: &Fixture, query: &str) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_mins(1);
    loop {
        let found = json_of(&call(f, "catalog_search", json!({"query": query})).await);
        let reading = found
            .get("missing")
            .and_then(Value::as_str)
            .is_some_and(|why| why.contains("still being read"));
        if !reading || std::time::Instant::now() > deadline {
            return found;
        }
    }
}

/// An archive of the client's game with one house and the class that names it.
fn game_house(f: &Fixture) {
    let config = b"class CfgPatches { class DZ_Structures_Residential { requiredAddons[] = {}; }; };\n\
        class CfgVehicles { class Land_Hut { scope = 1; model = \"\\DZ\\structures\\residential\\hut.p3d\"; \
        displayName = \"Fisherman's\x07 hut\"; descriptionShort = \"Smells of fish\"; }; };\n";
    pack(
        &f.fakes.steam.join("steamapps/common/DayZ"),
        "Addons/structures_residential.pbo",
        "DZ\\structures\\residential",
        &[("hut.p3d", box_model()), ("config.cpp", config.to_vec())],
    );
}

#[tokio::test]
async fn catalog_search_finds_by_display_name() {
    let f = start_roads(true).await;
    game_house(&f);
    let found = search_models(&f, "fisherman").await;
    let models = found["models"].as_array().unwrap();
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["more"], false, "{found}");
    let hut = &models[0];
    assert_eq!(hut["path"], "dz\\structures\\residential\\hut.p3d", "{hut}");
    assert_eq!(
        hut["name"], "Fisherman's  hut",
        "control characters are out"
    );
    assert_eq!(hut["description"], "Smells of fish");
    assert_eq!(hut["category"], "Buildings");
    assert_eq!(hut["classes"], json!(["Land_Hut"]));
    assert_eq!(hut["mod"], Value::Null);
    assert_eq!(hut["length_m"], 6.0);
    assert_eq!(hut["width_m"], 4.0);
    assert_eq!(hut["height_m"], 2.0);
    assert_eq!(hut["footprint"].as_array().unwrap().len(), 4);
    assert!(
        hut["group"].as_str().unwrap().starts_with("Buildings"),
        "{hut}"
    );

    // the model is placed by the path the search gave
    let placed = call(
        &f,
        "model_place",
        json!({"model": hut["path"], "point": [700, 700]}),
    )
    .await;
    assert_ne!(placed.is_error, Some(true), "{}", text(&placed));

    // the road items are found with their readable names, as before
    let roads = search_models(&f, "asf1 straight").await;
    let first = &roads["models"][0];
    assert!(
        first["name"].as_str().unwrap().starts_with("Straight"),
        "{first}"
    );
    assert_eq!(first["category"], "Roads");
}

#[tokio::test]
async fn catalog_search_covers_the_mods_of_the_project() {
    let f = start_roads(true).await;
    game_house(&f);
    let before = search_models(&f, "tent").await;
    assert_eq!(before["total"], 0, "{before}");
    // the project's mods changed: the models are read again
    let tent = folder_mod(&f, "camping");
    let found = search_models(&f, "tent").await;
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["models"][0]["path"], tent);
    assert_eq!(found["models"][0]["mod"], "camping");
    assert_eq!(found["models"][0]["category"], "camping");
}

#[tokio::test]
async fn catalog_search_without_the_game_still_finds_the_road_items() {
    let f = start_roads(true).await;
    std::fs::remove_dir_all(f.fakes.steam.join("steamapps/common/DayZ")).unwrap();
    let found = search_models(&f, "asf1 6").await;
    assert!(found["total"].as_u64().unwrap() > 0, "{found}");
    let why = found["missing"].as_str().unwrap();
    assert!(why.contains("game"), "{why}");
}

#[tokio::test]
async fn catalog_search_of_the_game_needs_no_server() {
    let f = start_roads(true).await;
    game_house(&f);
    std::fs::remove_dir_all(f.fakes.steam.join("steamapps/common/DayZServer")).unwrap();
    let found = search_models(&f, "fisherman").await;
    assert_eq!(found["total"], 1, "{found}");
}

#[tokio::test]
async fn catalog_search_with_nothing_to_search_says_every_reason() {
    let f = start_roads(true).await;
    let common = f.fakes.steam.join("steamapps/common");
    std::fs::remove_dir_all(common.join("DayZServer")).unwrap();
    std::fs::remove_dir_all(common.join("DayZ")).unwrap();
    let answer = call(&f, "catalog_search", json!({"query": "asf1"})).await;
    assert_eq!(answer.is_error, Some(true), "{}", text(&answer));
    // why the road pieces are missing, and why the rest is
    let why = text(&answer);
    assert!(why.contains("game's models cannot be read"), "{why}");
    assert!(why.matches("cannot be read").count() >= 2, "{why}");
}

#[tokio::test]
async fn a_search_reads_again_a_mod_that_gave_no_models() {
    let f = start_roads(true).await;
    game_house(&f);
    let tent = folder_mod(&f, "camping");
    // the download is not finished: no archive yet
    let addons = f.fakes.root.parent().unwrap().join("mods/camping/addons");
    let archive = std::fs::read(addons.join("content.pbo")).unwrap();
    std::fs::remove_file(addons.join("content.pbo")).unwrap();
    let before = search_models(&f, "tent").await;
    assert_eq!(before["total"], 0, "{before}");
    std::fs::write(addons.join("content.pbo"), archive).unwrap();
    let found = search_models(&f, "tent").await;
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["models"][0]["path"], tent);
}

#[tokio::test]
async fn a_footprint_stands_around_the_point_the_model_is_placed_at() {
    let f = start_roads(true).await;
    // the bounding centre is at (5, 3, -6) from the author's zero: the box runs from 2 to 8 along x and from -10 to
    // -2 along z, the model's length
    pack(
        &f.fakes.steam.join("steamapps/common/DayZ"),
        "Addons/off.pbo",
        "DZ\\structures\\residential",
        &[(
            "off.p3d",
            naves_formats::odol::synthetic::boxed_model_bytes(
                [-3.0, -1.0, -4.0],
                [3.0, 1.0, 4.0],
                [5.0, 3.0, -6.0],
            ),
        )],
    );
    let found = search_models(&f, "off").await;
    assert_eq!(found["total"], 1, "{found}");
    let model = &found["models"][0];
    assert_eq!(model["length_m"], 8.0, "{model}");
    assert_eq!(model["width_m"], 6.0, "{model}");
    assert_eq!(
        model["footprint"],
        json!([[-10.0, 2.0], [-2.0, 2.0], [-2.0, 8.0], [-10.0, 8.0]]),
        "{model}"
    );
}
