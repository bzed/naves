// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Selecting the elements of an import window from extracts.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use naves_core::heightmap::MapGeo;
use naves_core::landcover::GeoWindow;
use naves_core::osmcopy::{CopyError, import_window_of, project_data, select, select_in_chunks};
use naves_core::project::Project;
use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
use naves_formats::osm_pbf::{PbfHeader, write_pbf};
use tempfile::TempDir;

const WINDOW: GeoWindow = GeoWindow {
    south: 47.0,
    west: 12.0,
    north: 47.1,
    east: 12.1,
};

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

fn relation(
    data: &mut OsmData,
    id: i64,
    members: &[(MemberType, i64, &str)],
    pairs: &[(&str, &str)],
) {
    data.relations.insert(
        id,
        Relation {
            id,
            members: members
                .iter()
                .map(|&(kind, id, role)| Member {
                    kind,
                    id,
                    role: role.to_string(),
                })
                .collect(),
            tags: tags(pairs),
        },
    );
}

fn write(dir: &TempDir, name: &str, data: &OsmData) -> PathBuf {
    let path = dir.path().join(name);
    let file = std::fs::File::create(&path).unwrap();
    write_pbf(data, &PbfHeader::default(), file).unwrap();
    path
}

fn select_one(data: &OsmData) -> naves_core::osmcopy::Selection {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "a.osm.pbf", data);
    select(&[path], WINDOW, &OsmData::default(), &|_| {}).unwrap()
}

/// A square of four corner nodes (ids `first..first + 4`) around (lat, lon), half a side `d`.
fn square(data: &mut OsmData, first: i64, lat: f64, lon: f64, d: f64) -> Vec<i64> {
    let corners = [
        (lat - d, lon - d),
        (lat - d, lon + d),
        (lat + d, lon + d),
        (lat + d, lon - d),
    ];
    let mut ids = Vec::new();
    for (i, (la, lo)) in corners.into_iter().enumerate() {
        let id = first + i64::try_from(i).unwrap();
        node(data, id, la, lo);
        ids.push(id);
    }
    ids.push(first);
    ids
}

#[test]
fn node_inside_is_kept() {
    let mut d = OsmData::default();
    node(&mut d, 1, 47.05, 12.05);
    let s = select_one(&d);
    assert!(s.data.nodes.contains_key(&1));
    assert_eq!(s.stats.nodes, 1);
}

#[test]
fn node_outside_unreferenced_is_dropped() {
    let mut d = OsmData::default();
    node(&mut d, 1, 48.0, 12.05);
    let s = select_one(&d);
    assert!(s.data.nodes.is_empty());
}

#[test]
fn way_with_one_node_inside_keeps_all_its_nodes() {
    let mut d = OsmData::default();
    node(&mut d, 1, 47.05, 12.05);
    node(&mut d, 2, 47.5, 12.5);
    node(&mut d, 3, 46.0, 11.0);
    way(&mut d, 10, &[3, 1, 2], &[("highway", "track")]);
    let s = select_one(&d);
    assert!(s.data.ways.contains_key(&10));
    assert_eq!(s.data.nodes.len(), 3);
    assert_eq!(s.data.ways[&10].tags["highway"], "track");
}

#[test]
fn multipolygon_with_one_member_inside_is_complete() {
    let mut d = OsmData::default();
    let a = square(&mut d, 1, 47.05, 12.05, 0.01);
    let b = square(&mut d, 10, 48.0, 13.0, 0.01);
    way(&mut d, 100, &a, &[]);
    way(&mut d, 101, &b, &[]);
    relation(
        &mut d,
        200,
        &[
            (MemberType::Way, 100, "outer"),
            (MemberType::Way, 101, "inner"),
        ],
        &[("type", "multipolygon"), ("landuse", "forest")],
    );
    let s = select_one(&d);
    assert!(s.data.relations.contains_key(&200));
    assert!(s.data.ways.contains_key(&101));
    assert!(s.data.nodes.contains_key(&12));
    assert_eq!(s.data.relations[&200].members.len(), 2);
}

#[test]
fn area_enclosing_the_window_is_kept() {
    let mut d = OsmData::default();
    let a = square(&mut d, 1, 47.05, 12.05, 1.0);
    way(&mut d, 100, &a, &[("landuse", "forest")]);
    let b = square(&mut d, 10, 47.05, 12.05, 2.0);
    way(&mut d, 101, &b, &[]);
    relation(
        &mut d,
        200,
        &[(MemberType::Way, 101, "outer")],
        &[("type", "multipolygon"), ("natural", "water")],
    );
    // a far area is not kept
    let far = square(&mut d, 20, 50.0, 15.0, 0.1);
    way(&mut d, 102, &far, &[("landuse", "forest")]);
    let s = select_one(&d);
    assert!(s.data.ways.contains_key(&100));
    assert!(s.data.relations.contains_key(&200));
    assert!(s.data.ways.contains_key(&101));
    assert!(s.data.nodes.contains_key(&13));
    assert!(s.data.nodes.contains_key(&4));
    assert!(!s.data.ways.contains_key(&102));
    assert!(!s.data.nodes.contains_key(&20));
}

fn route_like(kind: &str) {
    let mut d = OsmData::default();
    node(&mut d, 1, 47.05, 12.05);
    node(&mut d, 2, 47.06, 12.06);
    node(&mut d, 3, 49.0, 14.0);
    node(&mut d, 4, 49.1, 14.1);
    way(&mut d, 10, &[1, 2], &[("highway", "path")]);
    way(&mut d, 11, &[3, 4], &[("highway", "path")]);
    relation(
        &mut d,
        20,
        &[(MemberType::Way, 10, ""), (MemberType::Way, 11, "")],
        &[("type", kind)],
    );
    let s = select_one(&d);
    assert!(s.data.relations.contains_key(&20));
    assert_eq!(s.data.relations[&20].members.len(), 2);
    assert!(s.data.ways.contains_key(&10));
    assert!(!s.data.ways.contains_key(&11));
    assert!(!s.data.nodes.contains_key(&3));
}

#[test]
fn route_relation_keeps_member_list_but_not_far_members() {
    route_like("route");
}

#[test]
fn boundary_relation_is_not_completed() {
    route_like("boundary");
}

#[test]
fn skip_excludes_known_ids_and_never_replaces() {
    let mut d = OsmData::default();
    node(&mut d, 1, 47.05, 12.05);
    node(&mut d, 2, 47.06, 12.06);
    way(&mut d, 10, &[1, 2], &[("highway", "path")]);
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "a.osm.pbf", &d);
    let mut skip = OsmData::default();
    node(&mut skip, 1, 47.0501, 12.0501);
    way(&mut skip, 10, &[1], &[("highway", "old")]);
    let s = select(&[path], WINDOW, &skip, &|_| {}).unwrap();
    assert!(!s.data.nodes.contains_key(&1));
    assert!(s.data.nodes.contains_key(&2));
    assert!(s.data.ways.is_empty());
    assert_eq!(s.stats.ways, 0);
}

#[test]
fn duplicate_ids_across_files_resolve_independent_of_order() {
    let dir = TempDir::new().unwrap();
    let mut a = OsmData::default();
    node(&mut a, 1, 47.05, 12.05);
    node(&mut a, 2, 47.06, 12.06);
    way(&mut a, 10, &[1, 2], &[("highway", "path")]);
    let mut b = a.clone();
    way(&mut b, 10, &[1, 2], &[("highway", "track")]);
    node(&mut b, 2, 47.07, 12.06);
    let pa = write(&dir, "a.osm.pbf", &a);
    let pb = write(&dir, "b.osm.pbf", &b);
    let none = OsmData::default();
    let ab = select(&[pa.clone(), pb.clone()], WINDOW, &none, &|_| {}).unwrap();
    let ba = select(&[pb, pa], WINDOW, &none, &|_| {}).unwrap();
    assert_eq!(ab.data, ba.data);
    assert_eq!(ab.data.ways.len(), 1);
    assert_eq!(ab.stats.passes, 4);
}

#[test]
fn import_keeps_only_selected_elements() {
    let mut d = OsmData::default();
    node(&mut d, 1, 47.05, 12.05);
    for i in 0..10_000_i64 {
        node(
            &mut d,
            1000 + i,
            50.0 + f64::from(i32::try_from(i).unwrap()) * 1e-5,
            15.0,
        );
    }
    for i in 0..1_000_i64 {
        way(
            &mut d,
            100 + i,
            &[1000 + i, 1001 + i],
            &[("highway", "path")],
        );
    }
    let s = select_one(&d);
    assert_eq!((s.stats.nodes, s.stats.ways, s.stats.relations), (1, 0, 0));
    assert_eq!(s.data.nodes.len(), 1);
}

#[test]
fn missing_file_error_names_it() {
    let err = select(
        &[Path::new("/nonexistent/x.osm.pbf").to_path_buf()],
        WINDOW,
        &OsmData::default(),
        &|_| {},
    )
    .unwrap_err();
    assert!(err.to_string().contains("x.osm.pbf"));
}

#[test]
fn a_window_over_the_whole_fixture_selects_everything_in_it() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/osm/koenigssee.osm.pbf");
    let (all, _) = naves_core::osmdata::read_copy(&path).unwrap();
    let world = GeoWindow {
        south: -90.0,
        west: -180.0,
        north: 90.0,
        east: 180.0,
    };
    let s = select(&[path], world, &OsmData::default(), &|_| {}).unwrap();
    assert_eq!(s.data, all);
    assert!(s.stats.ways > 100);
}

#[test]
fn a_relation_of_a_skipped_way_in_the_window_is_kept() {
    let mut d = OsmData::default();
    node(&mut d, 1, 47.05, 12.05);
    node(&mut d, 2, 47.06, 12.06);
    way(&mut d, 10, &[1, 2], &[("highway", "path")]);
    relation(
        &mut d,
        20,
        &[(MemberType::Way, 10, "")],
        &[("type", "route")],
    );
    relation(
        &mut d,
        21,
        &[(MemberType::Node, 1, "")],
        &[("type", "site")],
    );
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "a.osm.pbf", &d);
    let mut skip = OsmData::default();
    node(&mut skip, 1, 47.05, 12.05);
    way(&mut skip, 10, &[1, 2], &[("highway", "path")]);
    let s = select(&[path], WINDOW, &skip, &|_| {}).unwrap();
    assert!(s.data.relations.contains_key(&20));
    assert!(s.data.relations.contains_key(&21));
    assert!(s.data.ways.is_empty());
    assert!(!s.data.nodes.contains_key(&1));
}

#[test]
fn a_multipolygon_whose_parts_are_in_a_second_file_is_complete() {
    let dir = TempDir::new().unwrap();
    let mut a = OsmData::default();
    let inner = square(&mut a, 1, 47.05, 12.05, 0.01);
    way(&mut a, 100, &inner, &[]);
    let mut b = OsmData::default();
    let far = square(&mut b, 10, 48.0, 13.0, 0.01);
    way(&mut b, 101, &far, &[]);
    relation(
        &mut b,
        200,
        &[
            (MemberType::Way, 100, "outer"),
            (MemberType::Way, 101, "inner"),
        ],
        &[("type", "multipolygon")],
    );
    let pa = write(&dir, "a.osm.pbf", &a);
    let pb = write(&dir, "b.osm.pbf", &b);
    let s = select(&[pa, pb], WINDOW, &OsmData::default(), &|_| {}).unwrap();
    assert!(s.data.relations.contains_key(&200));
    assert!(s.data.ways.contains_key(&101));
    assert!(s.data.nodes.contains_key(&13));
}

#[test]
fn a_new_way_with_nodes_already_known_lacks_only_those_nodes() {
    let mut d = OsmData::default();
    node(&mut d, 1, 47.05, 12.05);
    node(&mut d, 2, 47.06, 12.06);
    node(&mut d, 3, 47.5, 12.5);
    way(&mut d, 10, &[1, 2, 3], &[("highway", "path")]);
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "a.osm.pbf", &d);
    let mut skip = OsmData::default();
    node(&mut skip, 1, 47.05, 12.05);
    node(&mut skip, 3, 47.5, 12.5);
    let s = select(&[path], WINDOW, &skip, &|_| {}).unwrap();
    assert_eq!(s.data.ways[&10].nodes, vec![1, 2, 3]);
    assert_eq!(s.data.nodes.keys().copied().collect::<Vec<_>>(), vec![2]);
}

// --- the window of an import and the data of a project ---------------------------------------------------------

#[test]
fn the_import_margin_is_a_real_kilometre_but_at_least_200_map_metres() {
    // 1000 m real at 1:2 are 500 map metres; at 1:10 they would be 100, the floor is 200
    for (scale, margin_map_m) in [(1.0, 1000.0), (0.5, 500.0), (0.1, 200.0)] {
        let mut project = Project::new("Margin", 47.0, 12.0, 2000.0);
        project.scale.horizontal = scale;
        let expected = MapGeo::new(&project).unwrap().window(margin_map_m).unwrap();
        assert_eq!(
            import_window_of(&project).unwrap(),
            expected,
            "scale {scale}"
        );
    }
}

#[test]
fn project_data_is_none_without_extracts_and_needs_a_copy_with_them() {
    let dir = TempDir::new().unwrap();
    let mut project = Project::new("Data", 47.0, 12.0, 2000.0);
    assert!(project_data(dir.path(), &project).unwrap().is_none());

    let mut data = OsmData::default();
    node(&mut data, 1, 47.0, 12.0);
    node(&mut data, 2, 47.001, 12.0);
    way(&mut data, 1, &[1, 2], &[("highway", "track")]);
    write(&dir, "a.osm.pbf", &data);
    project.sources.osm = vec![PathBuf::from("a.osm.pbf")];
    // extracts are listed but there is no copy: never read the extracts instead
    let error = project_data(dir.path(), &project).unwrap_err();
    assert!(matches!(error, CopyError::Missing), "{error}");
    assert!(error.to_string().contains("naves osm import"), "{error}");
}

/// A project with a copy that holds one way and covers the import window of the project as it is.
fn project_with_a_copy(dir: &TempDir) -> (Project, GeoWindow) {
    use naves_core::osmcopy::{
        Added, COPY_MANIFEST, COPY_PBF, ImportRecord, MANIFEST_FORMAT, Manifest, render_manifest,
        sha256_hex_of,
    };
    let mut project = Project::new("Copy", 47.0, 12.0, 2000.0);
    project.sources.osm = vec![PathBuf::from("a.osm.pbf")];
    let window = import_window_of(&project).unwrap();
    let mut data = OsmData::default();
    node(&mut data, 1, 47.0, 12.0);
    node(&mut data, 2, 47.001, 12.0);
    way(&mut data, 1, &[1, 2], &[("highway", "track")]);
    let mut pbf = Vec::new();
    write_pbf(&data, &PbfHeader::default(), &mut pbf).unwrap();
    std::fs::create_dir_all(dir.path().join("osm")).unwrap();
    std::fs::write(dir.path().join(COPY_PBF), &pbf).unwrap();
    let manifest = Manifest {
        format: MANIFEST_FORMAT,
        pbf_sha256: sha256_hex_of(&pbf),
        import: vec![ImportRecord {
            window,
            sources: Vec::new(),
            added: Added::default(),
            refresh: false,
        }],
    };
    std::fs::write(
        dir.path().join(COPY_MANIFEST),
        render_manifest(&manifest).unwrap(),
    )
    .unwrap();
    (project, window)
}

#[test]
fn a_map_moved_inside_the_margin_still_loads_the_copy() {
    use naves_core::osmcopy::project_copy;
    let dir = TempDir::new().unwrap();
    let (mut project, _) = project_with_a_copy(&dir);
    // about 500 m north: the import margin is 1 km
    project.area.center_lat += 500.0 / 111_000.0;
    let (data, manifest) = project_copy(dir.path(), &project).unwrap().unwrap();
    assert!(data.ways.contains_key(&1));
    assert_eq!(manifest.import.len(), 1);
}

#[test]
fn the_copy_must_cover_the_readers_margin_around_the_map() {
    use naves_core::osmcopy::{READ_MARGIN_M, project_copy};
    let dir = TempDir::new().unwrap();
    let (mut project, window) = project_with_a_copy(&dir);
    let frame = MapGeo::new(&project).unwrap();
    let bare = frame.window(0.0).unwrap();
    let margin_deg = frame.window(READ_MARGIN_M).unwrap().north - bare.north;
    // the map's own edge ends inside the import window, half a reader's margin from its north edge: the readers
    // look past it, so a strip of the margin has no data
    project.area.center_lat += (window.north - bare.north) - margin_deg / 2.0;
    let area = MapGeo::new(&project).unwrap().window(0.0).unwrap();
    assert!(area.north < window.north, "the map itself is covered");
    let error = project_copy(dir.path(), &project).unwrap_err();
    let CopyError::NotCovering { missing } = error else {
        panic!("expected NotCovering, got {error}");
    };
    assert!(missing.south >= window.north - 1e-9, "{missing:?}");
}

#[test]
fn a_map_moved_out_names_the_part_that_is_missing() {
    use naves_core::osmcopy::project_copy;
    let dir = TempDir::new().unwrap();
    let (mut project, window) = project_with_a_copy(&dir);
    // 3 km north: the map's northern part is beyond the window
    project.area.center_lat += 3000.0 / 111_000.0;
    let area = MapGeo::new(&project)
        .unwrap()
        .window(naves_core::osmcopy::READ_MARGIN_M)
        .unwrap();
    let error = project_copy(dir.path(), &project).unwrap_err();
    let CopyError::NotCovering { missing } = error else {
        panic!("expected NotCovering, got {error}");
    };
    let eps = 1e-9;
    assert!((missing.south - window.north).abs() < eps, "{missing:?}");
    assert!((missing.north - area.north).abs() < eps, "{missing:?}");
    assert!(missing.west >= area.west - eps && missing.east <= area.east + eps);
    assert!(missing.west <= missing.east);
}

#[test]
fn small_chunks_of_area_nodes_select_the_same() {
    let dir = TempDir::new().unwrap();
    let mut d = OsmData::default();
    node(&mut d, 1, 47.05, 12.05);
    // areas that enclose the window, overlap it and miss it, closed ways and a multipolygon of two open parts
    for (i, (lat, lon)) in [(46.9, 11.9), (47.0, 11.5), (48.0, 13.0), (47.5, 12.5)]
        .into_iter()
        .enumerate()
    {
        let base = 100 + i64::try_from(i).unwrap() * 10;
        node(&mut d, base, lat, lon);
        node(&mut d, base + 1, lat, lon + 0.3);
        node(&mut d, base + 2, lat + 0.3, lon + 0.3);
        node(&mut d, base + 3, lat + 0.3, lon);
        way(
            &mut d,
            base,
            &[base, base + 1, base + 2, base + 3, base],
            &[("landuse", "forest")],
        );
    }
    node(&mut d, 200, 46.9, 11.9);
    node(&mut d, 201, 46.9, 12.3);
    node(&mut d, 202, 47.3, 12.3);
    node(&mut d, 203, 47.3, 11.9);
    way(&mut d, 300, &[200, 201, 202], &[]);
    way(&mut d, 301, &[202, 203, 200], &[]);
    relation(
        &mut d,
        400,
        &[
            (MemberType::Way, 300, "outer"),
            (MemberType::Way, 301, "outer"),
        ],
        &[("type", "multipolygon"), ("natural", "water")],
    );
    let path = write(&dir, "a.osm.pbf", &d);
    let none = OsmData::default();
    let whole = select(std::slice::from_ref(&path), WINDOW, &none, &|_| {}).unwrap();
    assert!(whole.data.ways.contains_key(&100) && !whole.data.ways.contains_key(&130));
    assert!(whole.data.relations.contains_key(&400));
    for chunk in [1, 3, 7] {
        let small =
            select_in_chunks(std::slice::from_ref(&path), WINDOW, &none, chunk, &|_| {}).unwrap();
        assert_eq!(small.data, whole.data, "chunk {chunk}");
        assert!(small.stats.passes > whole.stats.passes, "chunk {chunk}");
    }
}

#[test]
fn a_relation_in_two_versions_is_decided_on_the_version_that_is_output() {
    let dir = TempDir::new().unwrap();
    let mut a = OsmData::default();
    // node 1 lies outside the window; way 10 encloses the window without a node in it, way 20 is far away
    node(&mut a, 1, 46.0, 11.0);
    for (id, lat, lon) in [
        (11, 46.9, 11.9),
        (12, 46.9, 12.3),
        (13, 47.3, 12.3),
        (14, 47.3, 11.9),
    ] {
        node(&mut a, id, lat, lon);
    }
    way(&mut a, 10, &[11, 12, 13, 14, 11], &[]);
    for (id, lat, lon) in [(21, 48.9, 13.9), (22, 48.9, 14.3), (23, 49.3, 14.3)] {
        node(&mut a, id, lat, lon);
    }
    way(&mut a, 20, &[21, 22, 23, 21], &[]);
    let tags_r = [("type", "multipolygon"), ("natural", "water")];
    let mut b = a.clone();
    // version A (least: a node member sorts before a way member) misses the window, version B reaches it
    relation(
        &mut a,
        400,
        &[(MemberType::Node, 1, ""), (MemberType::Way, 20, "outer")],
        &tags_r,
    );
    relation(&mut b, 400, &[(MemberType::Way, 10, "outer")], &tags_r);
    let pa = write(&dir, "a.osm.pbf", &a);
    let pb = write(&dir, "b.osm.pbf", &b);
    let none = OsmData::default();
    for files in [[pa.clone(), pb.clone()], [pb, pa]] {
        let s = select(&files, WINDOW, &none, &|_| {}).unwrap();
        assert!(!s.data.relations.contains_key(&400));
        assert!(!s.data.ways.contains_key(&10) && !s.data.ways.contains_key(&20));
    }
}

#[test]
fn the_progress_callback_gets_one_line_per_pass() {
    let dir = TempDir::new().unwrap();
    let mut d = OsmData::default();
    node(&mut d, 1, 47.05, 12.05);
    node(&mut d, 2, 47.051, 12.05);
    way(&mut d, 1, &[1, 2], &[("highway", "track")]);
    let path = write(&dir, "a.osm.pbf", &d);
    let lines = std::cell::RefCell::new(Vec::<String>::new());
    let s = select(&[path], WINDOW, &OsmData::default(), &|l| {
        lines.borrow_mut().push(l.to_string());
    })
    .unwrap();
    let lines = lines.into_inner();
    assert_eq!(lines.len(), s.stats.passes, "{lines:?}");
    assert!(
        lines[0].starts_with("Reading the OSM extracts, pass 1:"),
        "{lines:?}"
    );
    assert!(lines.iter().all(|l| !l.is_empty()));
}

#[test]
fn a_damaged_copy_is_looked_at_once_more() {
    use naves_core::osmcopy::retry_damaged;
    let damaged = || CopyError::Damaged {
        path: PathBuf::from("osm/copy.toml"),
        reason: "half written".to_string(),
    };
    let mut calls = 0;
    let got = retry_damaged(std::time::Duration::ZERO, || {
        calls += 1;
        if calls == 1 {
            Err(damaged())
        } else {
            Ok(calls)
        }
    });
    assert_eq!(got.unwrap(), 2, "the second look is the answer");
    let mut calls = 0;
    let got: Result<(), _> = retry_damaged(std::time::Duration::ZERO, || {
        calls += 1;
        Err(damaged())
    });
    assert!(matches!(got, Err(CopyError::Damaged { .. })));
    assert_eq!(calls, 2, "once more, not forever");
    let mut calls = 0;
    let got: Result<(), _> = retry_damaged(std::time::Duration::ZERO, || {
        calls += 1;
        Err(CopyError::Missing)
    });
    assert!(matches!(got, Err(CopyError::Missing)));
    assert_eq!(calls, 1, "only damage is waited for");
}

#[test]
fn a_manifest_with_too_many_imports_is_damaged() {
    use naves_core::osmcopy::{MAX_IMPORTS, parse_manifest};
    let one = "[[import]]\nrefresh = false\nsources = []\n[import.window]\nsouth = 0.0\nwest = 0.0\nnorth = 1.0\neast = 1.0\n[import.added]\nnodes = 0\nways = 0\nrelations = 0\n";
    let text = |n: usize| format!("format = 1\npbf_sha256 = \"x\"\n{}", one.repeat(n));
    let ok = parse_manifest(&text(MAX_IMPORTS), Path::new("copy.toml"));
    assert_eq!(ok.unwrap().import.len(), MAX_IMPORTS);
    let err = parse_manifest(&text(MAX_IMPORTS + 1), Path::new("copy.toml")).unwrap_err();
    assert!(matches!(err, CopyError::Damaged { .. }), "{err}");
    assert!(err.to_string().contains("256"), "{err}");
}
