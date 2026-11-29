// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project's own OSM copy: first import, extend, refresh (synthetic extracts only).

#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use naves_core::landcover::GeoWindow;
use naves_core::osmcopy::{
    Added, COPY_MANIFEST, COPY_PBF, CopyError, ImportRecord, Manifest, SourceRecord, covers,
    load_copy,
};
use naves_core::project::Project;
use naves_export::osm_import::{
    IMPORT_LOCK, ImportOutcome, OsmImportError, import, import_window, import_with,
};
use naves_formats::osm::{Node, OsmData, Way};
use naves_formats::osm_pbf::{PbfHeader, write_pbf};
use tempfile::TempDir;

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

fn node(data: &mut OsmData, id: i64, lat: f64, lon: f64) {
    data.nodes.insert(
        id,
        Node {
            id,
            lat,
            lon,
            tags: BTreeMap::new(),
        },
    );
}

fn way(data: &mut OsmData, id: i64, nodes: &[i64], pairs: &[(&str, &str)]) {
    data.ways.insert(
        id,
        Way {
            id,
            nodes: nodes.to_vec(),
            tags: tags(pairs),
        },
    );
}

fn write_extract(dir: &Path, name: &str, data: &OsmData, header: &PbfHeader) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    write_pbf(data, header, std::fs::File::create(path).unwrap()).unwrap();
}

/// Way 1 near the first centre (47.0, 12.0) and across the seam (nodes 1, 2), way 2 near (47.03, 12.0).
fn extract(way1_tags: &[(&str, &str)]) -> OsmData {
    let mut d = OsmData::default();
    node(&mut d, 1, 47.0, 12.0);
    node(&mut d, 2, 47.015, 12.0);
    way(&mut d, 1, &[1, 2], way1_tags);
    node(&mut d, 3, 47.03, 12.0);
    node(&mut d, 4, 47.035, 12.001);
    way(&mut d, 2, &[3, 4], &[("highway", "track")]);
    // far away from both
    node(&mut d, 5, 48.0, 13.0);
    node(&mut d, 6, 48.001, 13.0);
    way(&mut d, 3, &[5, 6], &[("highway", "path")]);
    d
}

fn project_at(dir: &Path, lat: f64, sources: &[&str]) -> Project {
    let mut p = Project::new("Copy", lat, 12.0, 2000.0);
    p.sources.osm = sources.iter().map(PathBuf::from).collect();
    p.save(dir).unwrap();
    p
}

fn stamped() -> PbfHeader {
    PbfHeader {
        replication_timestamp: Some(1_700_000_000),
        bbox: None,
    }
}

fn setup() -> (TempDir, Project) {
    let dir = TempDir::new().unwrap();
    write_extract(
        dir.path(),
        "osm/a.osm.pbf",
        &extract(&[("highway", "residential")]),
        &stamped(),
    );
    let p = project_at(dir.path(), 47.0, &["osm/a.osm.pbf"]);
    (dir, p)
}

fn manifest_of(dir: &Path) -> Manifest {
    load_copy(dir).unwrap().unwrap().1
}

#[test]
fn first_import_writes_both_files() {
    let (dir, p) = setup();
    let outcome = import(dir.path(), &p, false).unwrap();
    let ImportOutcome::Created(added) = outcome else {
        panic!("expected Created, got {outcome:?}");
    };
    assert_eq!((added.nodes, added.ways), (2, 1), "way 1 only");
    assert!(dir.path().join(COPY_PBF).is_file());
    assert!(dir.path().join(COPY_MANIFEST).is_file());
    let (data, manifest) = load_copy(dir.path()).unwrap().unwrap();
    assert!(data.ways.contains_key(&1) && !data.ways.contains_key(&3));
    assert_eq!(manifest.import.len(), 1);
    let record = &manifest.import[0];
    assert_eq!(record.window, import_window(&p).unwrap());
    assert_eq!(record.sources.len(), 1);
    assert_eq!(record.sources[0].path, PathBuf::from("osm/a.osm.pbf"));
    assert_eq!(record.sources[0].sha256.len(), 64);
    assert_eq!(record.added, added);
    assert!(!record.refresh);
}

#[test]
fn second_import_of_same_area_is_up_to_date() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    let before = std::fs::read(dir.path().join(COPY_PBF)).unwrap();
    assert!(matches!(
        import(dir.path(), &p, false).unwrap(),
        ImportOutcome::UpToDate
    ));
    assert_eq!(std::fs::read(dir.path().join(COPY_PBF)).unwrap(), before);
    assert_eq!(manifest_of(dir.path()).import.len(), 1);
}

#[test]
fn moved_area_extends_and_keeps_old_elements_byte_identical() {
    let (dir, p) = setup();
    // a second extract with a newer version of way 1 and everything else
    write_extract(
        dir.path(),
        "osm/b.osm.pbf",
        &extract(&[("highway", "primary")]),
        &stamped(),
    );
    import(dir.path(), &p, false).unwrap();
    let (old, _) = load_copy(dir.path()).unwrap().unwrap();

    let moved = project_at(dir.path(), 47.03, &["osm/a.osm.pbf", "osm/b.osm.pbf"]);
    let outcome = import(dir.path(), &moved, false).unwrap();
    assert!(
        matches!(outcome, ImportOutcome::Extended(a) if a.ways >= 1),
        "{outcome:?}"
    );
    let (data, manifest) = load_copy(dir.path()).unwrap().unwrap();
    for (id, n) in &old.nodes {
        assert_eq!(data.nodes.get(id), Some(n), "node {id}");
    }
    assert_eq!(data.ways[&1], old.ways[&1]);
    assert_eq!(data.ways[&1].tags["highway"], "residential", "old stays");
    assert!(data.ways.contains_key(&2) && data.nodes.contains_key(&4));
    assert_eq!(manifest.import.len(), 2);
    assert_eq!(manifest.import[0].sources.len(), 1);
    assert_eq!(manifest.import[1].sources.len(), 2);
}

#[test]
fn extend_stops_when_a_source_changed() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    let pbf = std::fs::read(dir.path().join(COPY_PBF)).unwrap();
    let toml = std::fs::read(dir.path().join(COPY_MANIFEST)).unwrap();
    write_extract(
        dir.path(),
        "osm/a.osm.pbf",
        &extract(&[("highway", "primary")]),
        &stamped(),
    );
    let moved = project_at(dir.path(), 47.03, &["osm/a.osm.pbf"]);
    let err = import(dir.path(), &moved, false).unwrap_err();
    match &err {
        OsmImportError::SourceChanged { path } => assert_eq!(path, Path::new("osm/a.osm.pbf")),
        other => panic!("expected SourceChanged, got {other:?}"),
    }
    assert!(err.to_string().contains("--refresh"), "{err}");
    assert_eq!(std::fs::read(dir.path().join(COPY_PBF)).unwrap(), pbf);
    assert_eq!(std::fs::read(dir.path().join(COPY_MANIFEST)).unwrap(), toml);
}

#[test]
fn refresh_replaces_the_copy() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    write_extract(
        dir.path(),
        "osm/a.osm.pbf",
        &extract(&[("highway", "primary")]),
        &stamped(),
    );
    let outcome = import(dir.path(), &p, true).unwrap();
    let ImportOutcome::Refreshed {
        added,
        changed_edits,
    } = outcome
    else {
        panic!("expected Refreshed, got {outcome:?}");
    };
    assert_eq!(added.ways, 1);
    assert!(
        changed_edits.is_empty(),
        "no edits, nothing changed under them"
    );
    let (data, manifest) = load_copy(dir.path()).unwrap().unwrap();
    assert_eq!(data.ways[&1].tags["highway"], "primary");
    assert_eq!(manifest.import.len(), 1);
    assert!(manifest.import[0].refresh);
}

#[test]
fn refresh_replaces_and_lists_changed_edits() {
    use naves_core::edits::ElementId;
    use naves_core::edits::ways::{By, WayAction, WayEdit, WayEdits, fingerprint};

    // ways 1 and 4 are on the map; the extract of the refresh changes the tags of way 1 and leaves way 4
    let with_way4 = |way1: &[(&str, &str)]| {
        let mut d = extract(way1);
        node(&mut d, 7, 47.001, 12.001);
        node(&mut d, 8, 47.002, 12.001);
        way(&mut d, 4, &[7, 8], &[("highway", "track")]);
        d
    };
    let dir = TempDir::new().unwrap();
    write_extract(
        dir.path(),
        "osm/a.osm.pbf",
        &with_way4(&[("highway", "residential")]),
        &stamped(),
    );
    let p = project_at(dir.path(), 47.0, &["osm/a.osm.pbf"]);
    import(dir.path(), &p, false).unwrap();
    let (old, _) = load_copy(dir.path()).unwrap().unwrap();
    let edit = |id: i64, action| {
        let way = &old.ways[&id];
        let deleted = action == WayAction::Delete;
        WayEdit {
            id: ElementId::from_raw(id).unwrap(),
            action,
            tags: if deleted {
                BTreeMap::new()
            } else {
                way.tags.clone()
            },
            nodes: if deleted {
                Vec::new()
            } else {
                way.nodes
                    .iter()
                    .map(|&n| ElementId::from_raw(n).unwrap())
                    .collect()
            },
            base: Some(fingerprint(&way.tags, &way.nodes)),
            by: By::User,
        }
    };
    let mut edits = WayEdits::default();
    edits.ways.push(edit(4, WayAction::Delete));
    edits.ways.push(edit(1, WayAction::Modify));
    edits.save(dir.path()).unwrap();

    write_extract(
        dir.path(),
        "osm/a.osm.pbf",
        &with_way4(&[("highway", "primary")]),
        &stamped(),
    );
    let outcome = import(dir.path(), &p, true).unwrap();
    let ImportOutcome::Refreshed { changed_edits, .. } = outcome else {
        panic!("expected Refreshed, got {outcome:?}");
    };
    assert_eq!(changed_edits, vec!["w1".to_string()], "way 4 is unchanged");
    let (data, _) = load_copy(dir.path()).unwrap().unwrap();
    assert_eq!(data.ways[&1].tags["highway"], "primary");
}

#[test]
fn refresh_repairs_a_damaged_copy() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    std::fs::remove_file(dir.path().join(COPY_PBF)).unwrap();
    assert!(matches!(
        import(dir.path(), &p, false),
        Err(OsmImportError::Copy(CopyError::Damaged { .. }))
    ));
    assert!(matches!(
        import(dir.path(), &p, true).unwrap(),
        ImportOutcome::Refreshed { .. }
    ));
    assert!(load_copy(dir.path()).unwrap().is_some());
    // an unparsable manifest is repaired too
    std::fs::write(dir.path().join(COPY_MANIFEST), "format = 99\n").unwrap();
    assert!(matches!(
        import(dir.path(), &p, true).unwrap(),
        ImportOutcome::Refreshed { .. }
    ));
}

#[test]
fn a_pbf_that_is_not_the_manifests_is_damaged() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    // another valid PBF in its place, as after a crash between the two renames
    let mut other = OsmData::default();
    node(&mut other, 99, 47.0, 12.0);
    write_extract(dir.path(), COPY_PBF, &other, &PbfHeader::default());
    let err = load_copy(dir.path()).unwrap_err();
    assert!(
        matches!(&err, CopyError::Damaged { reason, .. } if reason.contains("--refresh")),
        "{err:?}"
    );
    assert!(import(dir.path(), &p, true).is_ok());
    assert!(load_copy(dir.path()).unwrap().is_some());
}

#[test]
fn an_extract_outside_the_window_is_an_error() {
    // by the header's bounding box
    let (dir, p) = setup();
    let header = PbfHeader {
        replication_timestamp: None,
        bbox: Some((50.0, 8.0, 51.0, 9.0)),
    };
    write_extract(dir.path(), "osm/far.osm.pbf", &extract(&[]), &header);
    let mut q = p.clone();
    q.sources.osm.push(PathBuf::from("osm/far.osm.pbf"));
    let err = import(dir.path(), &q, false).unwrap_err();
    assert!(
        matches!(&err, OsmImportError::SourceOutsideWindow { path } if path == Path::new("osm/far.osm.pbf")),
        "{err:?}"
    );
    // without a box: nothing of the file lies in the window
    let mut other = OsmData::default();
    node(&mut other, 1, 10.0, 10.0);
    node(&mut other, 2, 10.001, 10.0);
    way(&mut other, 1, &[1, 2], &[("highway", "path")]);
    write_extract(dir.path(), "osm/far.osm.pbf", &other, &PbfHeader::default());
    let err = import(dir.path(), &q, false).unwrap_err();
    assert!(
        matches!(err, OsmImportError::SourceOutsideWindow { .. }),
        "{err:?}"
    );
    assert!(!dir.path().join(COPY_PBF).exists(), "nothing written");
}

#[test]
fn copy_is_reproducible() {
    let run = || {
        let (dir, p) = setup();
        import(dir.path(), &p, false).unwrap();
        (
            std::fs::read(dir.path().join(COPY_PBF)).unwrap(),
            std::fs::read(dir.path().join(COPY_MANIFEST)).unwrap(),
            dir,
        )
    };
    let (pbf_a, toml_a, _a) = run();
    let (pbf_b, toml_b, _b) = run();
    assert_eq!(pbf_a, pbf_b);
    assert_eq!(toml_a, toml_b);
}

#[test]
fn manifest_without_pbf_is_an_error() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    std::fs::remove_file(dir.path().join(COPY_PBF)).unwrap();
    let err = load_copy(dir.path()).unwrap_err();
    assert!(
        matches!(&err, CopyError::Damaged { path, .. } if path.ends_with("copy.toml")),
        "{err:?}"
    );
}

#[test]
fn pbf_without_manifest_is_an_error() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    std::fs::remove_file(dir.path().join(COPY_MANIFEST)).unwrap();
    let err = load_copy(dir.path()).unwrap_err();
    assert!(
        matches!(&err, CopyError::Damaged { path, .. } if path.ends_with("copy.osm.pbf")),
        "{err:?}"
    );
}

#[test]
fn no_copy_loads_as_none_and_a_bad_manifest_is_damaged() {
    let dir = TempDir::new().unwrap();
    assert!(load_copy(dir.path()).unwrap().is_none());
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    std::fs::write(dir.path().join(COPY_MANIFEST), "format = 2\n").unwrap();
    assert!(matches!(
        load_copy(dir.path()),
        Err(CopyError::Damaged { .. })
    ));
    std::fs::write(dir.path().join(COPY_MANIFEST), "not [ toml").unwrap();
    assert!(matches!(
        load_copy(dir.path()),
        Err(CopyError::Damaged { .. })
    ));
}

#[test]
fn replication_timestamp_is_recorded() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    let source = &manifest_of(dir.path()).import[0].sources[0];
    assert_eq!(
        source.replication_timestamp.as_deref(),
        Some("2023-11-14T22:13:20Z")
    );
    assert_eq!(source.modified, None);

    // an extract without a timestamp records the file's modification time
    let dir = TempDir::new().unwrap();
    write_extract(
        dir.path(),
        "osm/a.osm.pbf",
        &extract(&[("highway", "residential")]),
        &PbfHeader::default(),
    );
    let p = project_at(dir.path(), 47.0, &["osm/a.osm.pbf"]);
    import(dir.path(), &p, false).unwrap();
    let source = &manifest_of(dir.path()).import[0].sources[0];
    assert_eq!(source.replication_timestamp, None);
    let modified = source.modified.as_deref().unwrap();
    assert!(
        modified.len() == 20 && modified.starts_with("20") && modified.ends_with('Z'),
        "{modified}"
    );
}

#[test]
fn a_missing_source_and_no_sources_are_errors() {
    let dir = TempDir::new().unwrap();
    let p = project_at(dir.path(), 47.0, &[]);
    assert!(matches!(
        import(dir.path(), &p, false),
        Err(OsmImportError::NoSources)
    ));
    let p = project_at(dir.path(), 47.0, &["osm/none.osm.pbf"]);
    let err = import(dir.path(), &p, false).unwrap_err();
    assert!(
        matches!(&err, OsmImportError::SourceMissing { path } if path == Path::new("osm/none.osm.pbf")),
        "{err:?}"
    );
}

fn win(south: f64, west: f64, north: f64, east: f64) -> GeoWindow {
    GeoWindow {
        south,
        west,
        north,
        east,
    }
}

fn manifest_of_windows(windows: &[GeoWindow]) -> Manifest {
    Manifest {
        format: 1,
        pbf_sha256: String::new(),
        import: windows
            .iter()
            .map(|&window| ImportRecord {
                window,
                sources: Vec::<SourceRecord>::new(),
                added: Added::default(),
                refresh: false,
            })
            .collect(),
    }
}

#[test]
fn covers_union_of_windows() {
    let m = manifest_of_windows(&[win(0.0, 0.0, 1.0, 1.0), win(0.0, 1.0, 1.0, 2.0)]);
    assert!(covers(&m, win(0.2, 0.5, 0.8, 1.5)), "across the seam");
    assert!(covers(&m, win(0.0, 0.0, 1.0, 2.0)), "exactly the union");
    assert!(!covers(&m, win(0.2, 0.5, 0.8, 2.1)), "past the east edge");
    // an L-shaped union does not cover its bounding box
    let l = manifest_of_windows(&[win(0.0, 0.0, 2.0, 1.0), win(0.0, 1.0, 1.0, 2.0)]);
    assert!(covers(&l, win(0.5, 0.5, 1.0, 1.5)));
    assert!(!covers(&l, win(0.5, 0.5, 1.5, 1.5)), "the notch");
    // a gap between windows is not covered
    let gap = manifest_of_windows(&[win(0.0, 0.0, 1.0, 1.0), win(0.0, 1.1, 1.0, 2.0)]);
    assert!(!covers(&gap, win(0.2, 0.5, 0.8, 1.5)));
    assert!(!covers(&manifest_of_windows(&[]), win(0.0, 0.0, 1.0, 1.0)));
}

#[test]
fn manifest_text_round_trips() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    let text = std::fs::read_to_string(dir.path().join(COPY_MANIFEST)).unwrap();
    assert!(text.starts_with("format = 1\n"), "{text}");
    let parsed = naves_core::osmcopy::parse_manifest(&text, Path::new("copy.toml")).unwrap();
    assert_eq!(parsed, manifest_of(dir.path()));
}

#[test]
fn an_import_reports_a_line_for_every_pass() {
    let (dir, p) = setup();
    let lines = std::cell::RefCell::new(Vec::<String>::new());
    let report = import_with(dir.path(), &p, false, &|l| {
        lines.borrow_mut().push(l.to_string());
    })
    .unwrap();
    assert!(matches!(report.outcome, ImportOutcome::Created(_)));
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let lines = lines.into_inner();
    assert!(lines.len() >= 3, "{lines:?}");
    assert!(
        lines[0].starts_with("Reading the OSM extracts, pass 1:"),
        "{lines:?}"
    );
}

fn bounded(south: f64, west: f64, north: f64, east: f64) -> PbfHeader {
    PbfHeader {
        replication_timestamp: Some(1_700_000_000),
        bbox: Some((south, west, north, east)),
    }
}

#[test]
fn extracts_that_do_not_cover_the_area_are_a_warning_not_an_error() {
    let dir = TempDir::new().unwrap();
    // the header's box holds the centre but not the whole import window
    write_extract(
        dir.path(),
        "osm/a.osm.pbf",
        &extract(&[("highway", "residential")]),
        &bounded(46.9995, 11.9995, 47.0005, 12.0005),
    );
    let p = project_at(dir.path(), 47.0, &["osm/a.osm.pbf"]);
    let report = import_with(dir.path(), &p, false, &|_| {}).unwrap();
    assert!(matches!(report.outcome, ImportOutcome::Created(_)));
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert!(
        report.warnings[0]
            .contains("do not cover the whole area to import (the map and its margin"),
        "{:?}",
        report.warnings
    );
    // an extract that holds the window says nothing
    write_extract(
        dir.path(),
        "osm/a.osm.pbf",
        &extract(&[("highway", "residential")]),
        &bounded(46.0, 11.0, 48.0, 13.0),
    );
    let report = import_with(dir.path(), &p, true, &|_| {}).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn an_added_extract_that_is_not_read_is_pointed_out() {
    let (dir, p) = setup();
    import(dir.path(), &p, false).unwrap();
    // the window is covered, so nothing is read; the list in naves.toml is another one now
    write_extract(
        dir.path(),
        "osm/b.osm.pbf",
        &extract(&[("highway", "track")]),
        &stamped(),
    );
    let both = project_at(dir.path(), 47.0, &["osm/a.osm.pbf", "osm/b.osm.pbf"]);
    let report = import_with(dir.path(), &both, false, &|_| {}).unwrap();
    assert_eq!(report.outcome, ImportOutcome::UpToDate);
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert!(
        report.warnings[0].contains("--refresh"),
        "{:?}",
        report.warnings
    );
    // with the list the copy was made from, nothing to say
    let report = import_with(dir.path(), &p, false, &|_| {}).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn a_refresh_lists_moved_nodes_whose_original_position_changed() {
    use naves_core::edits::ElementId;
    use naves_core::edits::ways::{By, NodeEdit, WayEdits};

    let dir = TempDir::new().unwrap();
    write_extract(
        dir.path(),
        "osm/a.osm.pbf",
        &extract(&[("highway", "residential")]),
        &stamped(),
    );
    let p = project_at(dir.path(), 47.0, &["osm/a.osm.pbf"]);
    import(dir.path(), &p, false).unwrap();
    // the user moved nodes 1 and 2 (base: where OSM has them now)
    let moved = |id: i64, lat: f64| NodeEdit {
        id: ElementId::from_raw(id).unwrap(),
        lat: lat + 0.0001,
        lon: 12.0,
        base: Some((lat, 12.0)),
        by: By::User,
    };
    let mut edits = WayEdits::default();
    edits.nodes.push(moved(1, 47.0));
    edits.nodes.push(moved(2, 47.015));
    edits.save(dir.path()).unwrap();
    // OSM moved node 1 by about 11 m and left node 2
    let mut changed = extract(&[("highway", "residential")]);
    node(&mut changed, 1, 47.0001, 12.0);
    write_extract(dir.path(), "osm/a.osm.pbf", &changed, &stamped());
    let outcome = import(dir.path(), &p, true).unwrap();
    let ImportOutcome::Refreshed { changed_edits, .. } = outcome else {
        panic!("expected Refreshed, got {outcome:?}");
    };
    assert_eq!(changed_edits, vec!["n1".to_string()]);
}

#[test]
fn only_one_import_runs_at_a_time() {
    let (dir, p) = setup();
    let lock = dir.path().join(IMPORT_LOCK);
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    // a running process: this one
    std::fs::write(&lock, format!("pid {}\n", std::process::id())).unwrap();
    let err = import(dir.path(), &p, false).unwrap_err();
    assert!(
        matches!(&err, OsmImportError::Locked { path } if path == &lock),
        "{err:?}"
    );
    assert!(err.to_string().contains(".import.lock"), "{err}");
    assert!(lock.is_file(), "the lock of the other import stays");
    assert!(!dir.path().join(COPY_PBF).exists(), "nothing was written");
    // a lock that is not there any more lets the import run, and the import removes its own
    std::fs::remove_file(&lock).unwrap();
    import(dir.path(), &p, false).unwrap();
    assert!(!lock.exists());
}

#[test]
fn a_lock_older_than_an_hour_is_taken_over_with_a_warning() {
    let (dir, p) = setup();
    let lock = dir.path().join(IMPORT_LOCK);
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let file = std::fs::File::create(&lock).unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_hours(2))
        .unwrap();
    drop(file);
    let report = import_with(dir.path(), &p, false, &|_| {}).unwrap();
    assert!(matches!(report.outcome, ImportOutcome::Created(_)));
    assert!(
        report.warnings.iter().any(|w| w.contains("taken over")),
        "{:?}",
        report.warnings
    );
    assert!(!lock.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_lock_of_a_stopped_import_is_taken_over_at_once() {
    let (dir, p) = setup();
    let lock = dir.path().join(IMPORT_LOCK);
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    // a fresh lock whose process does not exist (above the kernel's largest pid, 2^22)
    std::fs::write(&lock, "pid 999999999\n").unwrap();
    let report = import_with(dir.path(), &p, false, &|_| {}).unwrap();
    assert!(matches!(report.outcome, ImportOutcome::Created(_)));
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("taken over") && w.contains("not running")),
        "{:?}",
        report.warnings
    );
    assert!(!lock.exists());
    let left: Vec<_> = std::fs::read_dir(lock.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n.to_string_lossy().contains("lock"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_project_without_extracts_gets_no_osm_folder() {
    let dir = TempDir::new().unwrap();
    let p = project_at(dir.path(), 47.0, &[]);
    assert!(matches!(
        import(dir.path(), &p, false),
        Err(OsmImportError::NoSources)
    ));
    assert!(!dir.path().join("osm").exists());
}

#[test]
fn a_failed_import_gives_its_lock_back() {
    let dir = TempDir::new().unwrap();
    let p = project_at(dir.path(), 47.0, &["osm/none.osm.pbf"]);
    assert!(import(dir.path(), &p, false).is_err());
    assert!(!dir.path().join(IMPORT_LOCK).exists());
}
