// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The build reads only the project's own copy of the OSM data: what it does without a copy, when the map left
//! the copy, when an extract changed, and what it reports and credits.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test code; failing loudly is the point"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use naves_core::heightmap::MapGeo;
use naves_core::osmcopy::{COPY_MANIFEST, CopyError, parse_manifest, render_manifest};
use naves_core::project::Project;
use naves_export::build::BuildError;
use naves_export::generate::{Stages, generate_with, read_source};
use naves_export::osm_import::import;
use naves_export::testing::FakeEnv;
use naves_formats::osm::{Node, OsmData, Way};
use naves_formats::osm_pbf::{PbfHeader, write_pbf};

const INSIDE: (f64, f64) = (47.55, 12.975);

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

/// Adds a way through the map points (in map metres) with fresh node ids from `first_node`.
fn add_way(
    data: &mut OsmData,
    frame: &MapGeo,
    id: i64,
    first_node: i64,
    points: &[(f64, f64)],
    pairs: &[(&str, &str)],
) {
    let mut ids = Vec::new();
    for (i, &(x, y)) in points.iter().enumerate() {
        if i > 0 && points.first() == Some(&(x, y)) {
            // a closed way ends on its first node
            ids.push(ids[0]);
            continue;
        }
        let node = first_node + i64::try_from(i).unwrap();
        let (lat, lon) = frame.to_geo(x, y).unwrap();
        data.nodes.insert(
            node,
            Node {
                id: node,
                lat,
                lon,
                tags: BTreeMap::new(),
            },
        );
        ids.push(node);
    }
    data.ways.insert(
        id,
        Way {
            id,
            nodes: ids,
            tags: tags(pairs),
        },
    );
}

fn write_extract(proj: &Path, name: &str, data: &OsmData, timestamp: i64) {
    let path = proj.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let header = PbfHeader {
        replication_timestamp: Some(timestamp),
        bbox: None,
    };
    write_pbf(data, &header, std::fs::File::create(path).unwrap()).unwrap();
}

/// A road, two railway lines and a meadow of 400 m by 400 m on the map.
fn extract(frame: &MapGeo) -> OsmData {
    let mut d = OsmData::default();
    add_way(
        &mut d,
        frame,
        1,
        100,
        &[(200.0, 750.0), (1200.0, 750.0)],
        &[("highway", "residential")],
    );
    add_way(
        &mut d,
        frame,
        2,
        200,
        &[(200.0, 300.0), (1200.0, 300.0)],
        &[("railway", "rail")],
    );
    add_way(
        &mut d,
        frame,
        3,
        300,
        &[(200.0, 400.0), (1200.0, 400.0)],
        &[("railway", "rail")],
    );
    let square = [
        (500.0, 900.0),
        (900.0, 900.0),
        (900.0, 1300.0),
        (500.0, 1300.0),
        (500.0, 900.0),
    ];
    add_way(&mut d, frame, 4, 400, &square, &[("landuse", "meadow")]);
    d
}

/// A project below `dir` with the DEM, the extract `osm/a.osm.pbf` listed (and not imported).
fn setup(dir: &Path) -> (PathBuf, FakeEnv, Project) {
    let env = FakeEnv::new(&dir.join("fake")).unwrap();
    let proj = dir.join("proj");
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dem/koenigssee.tif");
    std::fs::copy(fixture, proj.join("dem/koenigssee.tif")).unwrap();
    let mut p = Project::new("Test", INSIDE.0, INSIDE.1, 1500.0);
    p.scale.horizontal = 1.0;
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.sources.dem = vec!["dem/koenigssee.tif".into()];
    p.sources.osm = vec!["osm/a.osm.pbf".into()];
    p.save(&proj).unwrap();
    let frame = MapGeo::new(&p).unwrap();
    write_extract(&proj, "osm/a.osm.pbf", &extract(&frame), 1_700_000_000);
    (proj, env, p)
}

/// Makes the copy cover only the southern half of its window: the map's area is then not covered.
fn shrink_the_copy(proj: &Path) {
    let path = proj.join(COPY_MANIFEST);
    let mut manifest = parse_manifest(&std::fs::read_to_string(&path).unwrap(), &path).unwrap();
    for record in &mut manifest.import {
        record.window.north = INSIDE.0;
    }
    std::fs::write(&path, render_manifest(&manifest).unwrap()).unwrap();
}

fn report(proj: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap()).unwrap()
}

fn rules_of(report: &serde_json::Value) -> Vec<String> {
    report["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["rule"].as_str().unwrap().to_string())
        .collect()
}

fn copy_error(e: &BuildError) -> &CopyError {
    match e {
        BuildError::OsmCopy(c) => c,
        other => panic!("expected an OsmCopy error, got {other}"),
    }
}

#[test]
fn old_project_needs_one_import() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, _p) = setup(dir.path());
    let err = build(&proj, &env.tools(), &|_| {}).unwrap_err();
    assert!(matches!(copy_error(&err), CopyError::Missing), "{err}");
    assert!(err.to_string().contains("naves osm import"), "{err}");
}

#[test]
fn build_stops_when_area_leaves_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, p) = setup(dir.path());
    import(&proj, &p, false).unwrap();
    shrink_the_copy(&proj);
    let err = build(&proj, &env.tools(), &|_| {}).unwrap_err();
    let CopyError::NotCovering { missing } = copy_error(&err) else {
        panic!("expected NotCovering: {err}");
    };
    assert!(missing.north > missing.south);
    let text = err.to_string();
    assert!(text.contains("naves osm import"), "{text}");
    assert!(text.contains("left the imported"), "{text}");
}

#[test]
fn read_source_and_surfaces_give_the_same_error() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, _env, p) = setup(dir.path());
    import(&proj, &p, false).unwrap();
    shrink_the_copy(&proj);
    let source = read_source(&proj, &p).unwrap_err().to_string();
    let hm = naves_core::heightmap::Heightmap {
        size: 2,
        cell_m: 1.0,
        h: vec![0.0; 4],
    };
    let surfaces = naves_core::surface::project_surfaces(&p, &proj, &hm)
        .unwrap_err()
        .to_string();
    assert_eq!(source, surfaces);
    assert!(source.contains("naves osm import"), "{source}");
}

#[test]
fn map_without_osm_builds_without_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, mut p) = setup(dir.path());
    p.sources.osm.clear();
    p.save(&proj).unwrap();
    build(&proj, &env.tools(), &|_| {}).unwrap();
    assert!(report(&proj)["osm"].is_null());
    assert!(
        !std::fs::read_to_string(proj.join("build/@naves_test/ATTRIBUTION.txt"))
            .unwrap()
            .contains("OpenStreetMap")
    );
}

#[test]
fn build_reads_the_copy_not_the_extracts() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, p) = setup(dir.path());
    import(&proj, &p, false).unwrap();
    std::fs::remove_file(proj.join("osm/a.osm.pbf")).unwrap();
    build(&proj, &env.tools(), &|_| {}).unwrap();
    assert_eq!(report(&proj)["osm"]["kinds"]["road"]["count"], 1);
}

#[test]
fn changed_extract_is_reported_not_used() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, p) = setup(dir.path());
    import(&proj, &p, false).unwrap();
    build(&proj, &env.tools(), &|_| {}).unwrap();
    let before = report(&proj);
    assert!(!rules_of(&before).contains(&"osm_source_changed".to_string()));
    // the extract gains a road
    let frame = MapGeo::new(&p).unwrap();
    let mut data = extract(&frame);
    add_way(
        &mut data,
        &frame,
        9,
        900,
        &[(300.0, 1100.0), (1100.0, 1100.0)],
        &[("highway", "residential")],
    );
    write_extract(&proj, "osm/a.osm.pbf", &data, 1_700_000_000);
    build(&proj, &env.tools(), &|_| {}).unwrap();
    let after = report(&proj);
    assert_eq!(
        after["osm"]["kinds"]["road"]["count"], 1,
        "the road is not used"
    );
    assert_eq!(after["roads"]["stretches"], before["roads"]["stretches"]);
    let rules = rules_of(&after);
    assert!(
        rules.contains(&"osm_source_changed".to_string()),
        "{rules:?}"
    );
    assert!(
        !rules.contains(&"osm_sources_changed".to_string()),
        "{rules:?}"
    );
}

#[test]
fn another_list_of_extracts_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, mut p) = setup(dir.path());
    import(&proj, &p, false).unwrap();
    std::fs::copy(proj.join("osm/a.osm.pbf"), proj.join("osm/b.osm.pbf")).unwrap();
    p.sources.osm.push("osm/b.osm.pbf".into());
    p.save(&proj).unwrap();
    build(&proj, &env.tools(), &|_| {}).unwrap();
    let rules = rules_of(&report(&proj));
    assert!(
        rules.contains(&"osm_sources_changed".to_string()),
        "{rules:?}"
    );
    assert!(
        !rules.contains(&"osm_source_changed".to_string()),
        "{rules:?}"
    );
}

#[test]
fn report_counts_kinds() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, p) = setup(dir.path());
    import(&proj, &p, false).unwrap();
    build(&proj, &env.tools(), &|_| {}).unwrap();
    let r = report(&proj);
    let kinds = &r["osm"]["kinds"];
    assert_eq!(kinds["railway"]["count"], 2);
    assert!(kinds["railway"]["length_km"].as_f64().unwrap() > 0.0);
    assert_eq!(kinds["ground"]["count"], 1);
    let area = kinds["ground"]["area_km2"].as_f64().unwrap();
    assert!(
        (area - 0.16).abs() < 0.005,
        "400 m by 400 m is 0.16 km2: {kinds}"
    );
    let length = kinds["railway"]["length_km"].as_f64().unwrap();
    assert!((length - 2.0).abs() < 0.01, "two lines of 1 km: {kinds}");
    let imports = r["osm"]["imports"].as_array().unwrap();
    assert_eq!(imports.len(), 1);
    assert_eq!(imports[0]["replication_timestamp"], "2023-11-14T22:13:20Z");
}

fn credits(proj: &Path) -> String {
    std::fs::read_to_string(proj.join("build/@naves_test/ATTRIBUTION.txt")).unwrap()
}

#[test]
fn credits_name_the_data_date() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, p) = setup(dir.path());
    import(&proj, &p, false).unwrap();
    build(&proj, &env.tools(), &|_| {}).unwrap();
    let text = credits(&proj);
    assert!(
        text.contains("https://www.openstreetmap.org/copyright (data of 2023-11-14)\n"),
        "{text}"
    );
}

#[test]
fn credits_name_both_dates_of_two_extracts() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, mut p) = setup(dir.path());
    let frame = MapGeo::new(&p).unwrap();
    write_extract(&proj, "osm/b.osm.pbf", &extract(&frame), 1_710_000_000);
    p.sources.osm.push("osm/b.osm.pbf".into());
    p.save(&proj).unwrap();
    import(&proj, &p, false).unwrap();
    build(&proj, &env.tools(), &|_| {}).unwrap();
    let text = credits(&proj);
    assert!(
        text.contains("(data of 2023-11-14 to 2024-03-09)"),
        "{text}"
    );
}

#[test]
fn generate_gives_the_summary_to_callers() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, p) = setup(dir.path());
    import(&proj, &p, false).unwrap();
    let generated = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
    assert_eq!(generated.osm.unwrap().kinds["railway"].count, 2);
}

#[test]
fn only_the_build_hashes_the_extracts() {
    let dir = tempfile::tempdir().unwrap();
    let (proj, env, p) = setup(dir.path());
    import(&proj, &p, false).unwrap();
    std::fs::write(proj.join("osm/a.osm.pbf"), b"not the extract any more").unwrap();
    // the road-only build: the rail findings of the copy are build-only too and not what this test is about
    let road_only = Stages {
        rail: false,
        ..Stages::NO_PLANTS
    };
    let generated = generate_with(&proj, &p, &env.tools(), road_only, &|_| {}).unwrap();
    assert!(generated.violations.iter().all(|v| !v.rule.is_build_only()));
    build(&proj, &env.tools(), &|_| {}).unwrap();
    assert!(rules_of(&report(&proj)).contains(&"osm_source_changed".to_string()));
}

/// [`naves_export::build::build`] without the plants ([`Stages::NO_PLANTS`]).
fn build(
    project_dir: &std::path::Path,
    tools: &naves_export::tools::Tools,
    progress: &dyn Fn(&str),
) -> Result<naves_export::build::BuildOutput, naves_export::build::BuildError> {
    naves_export::build::build_with(project_dir, tools, Stages::NO_PLANTS, progress)
}

/// [`naves_export::generate::generate`] without the plants ([`Stages::NO_PLANTS`]).
fn generate(
    project_dir: &std::path::Path,
    project: &naves_core::project::Project,
    tools: &naves_export::tools::Tools,
    progress: &dyn Fn(&str),
) -> Result<naves_export::generate::Generated, naves_export::build::BuildError> {
    naves_export::generate::generate_with(project_dir, project, tools, Stages::NO_PLANTS, progress)
}
