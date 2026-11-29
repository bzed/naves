// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading a whole PBF file into `OsmData`.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use naves_core::osm::OsmError;
use naves_core::osmdata::{read_copy, read_copy_from_bytes, read_header};
use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
use naves_formats::osm_pbf::{PbfHeader, write_pbf};

fn koenigssee() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/osm/koenigssee.osm.pbf")
}

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

fn sample() -> OsmData {
    let mut data = OsmData::default();
    for (id, lat, lon) in [(1, 47.5, 12.5), (2, 47.5005, 12.5005), (3, 47.501, 12.5)] {
        data.nodes.insert(
            id,
            Node {
                id,
                lat,
                lon,
                tags: if id == 2 {
                    tags(&[("name", "Bank"), ("amenity", "bench")])
                } else {
                    BTreeMap::new()
                },
            },
        );
    }
    // node 99 is not in the data: ways keep their node lists exactly
    data.ways.insert(
        10,
        Way {
            id: 10,
            nodes: vec![1, 2, 3, 1, 99],
            tags: tags(&[("highway", "track")]),
        },
    );
    data.relations.insert(
        20,
        Relation {
            id: 20,
            members: vec![
                Member {
                    kind: MemberType::Way,
                    id: 10,
                    role: "outer".to_string(),
                },
                Member {
                    kind: MemberType::Node,
                    id: 2,
                    role: String::new(),
                },
                Member {
                    kind: MemberType::Relation,
                    id: 21,
                    role: "sub".to_string(),
                },
            ],
            tags: tags(&[("type", "multipolygon")]),
        },
    );
    data
}

fn written(data: &OsmData, header: &PbfHeader) -> Vec<u8> {
    let mut bytes = Vec::new();
    write_pbf(data, header, &mut bytes).unwrap();
    bytes
}

#[test]
fn copy_round_trips_through_osmdata() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("copy.osm.pbf");
    let header = PbfHeader {
        replication_timestamp: Some(1_700_000_000),
        bbox: Some((47.4, 12.4, 47.6, 12.6)),
    };
    let data = sample();
    std::fs::write(&path, written(&data, &header)).unwrap();

    let (read, read_header_) = read_copy(&path).unwrap();
    assert_same_but_coordinates(&read, &data);
    assert_eq!(read_header_.replication_timestamp, Some(1_700_000_000));
    let (s, w, n, e) = read_header_.bbox.unwrap();
    for (got, want) in [(s, 47.4), (w, 12.4), (n, 47.6), (e, 12.6)] {
        assert!((got - want).abs() < 1e-8, "{got} vs {want}");
    }
    assert_eq!(read_header(&path).unwrap(), read_header_);

    let (from_bytes, _) = read_copy_from_bytes(&written(&data, &header)).unwrap();
    assert_same_but_coordinates(&from_bytes, &data);
}

/// The writer quantizes to 100 nanodegrees, so coordinates are compared within 1e-7 degrees, all else exactly.
fn assert_same_but_coordinates(read: &OsmData, want: &OsmData) {
    assert_eq!(read.ways, want.ways);
    assert_eq!(read.relations, want.relations);
    assert_eq!(
        read.nodes.keys().collect::<Vec<_>>(),
        want.nodes.keys().collect::<Vec<_>>()
    );
    for (id, node) in &want.nodes {
        let got = &read.nodes[id];
        assert_eq!(got.tags, node.tags);
        assert!((got.lat - node.lat).abs() < 1e-7, "lat of {id}");
        assert!((got.lon - node.lon).abs() < 1e-7, "lon of {id}");
    }
}

#[test]
fn coordinates_match_osmpbf() {
    let (data, _) = read_copy(&koenigssee()).unwrap();
    let mut direct = BTreeMap::new();
    osmpbf::ElementReader::from_path(koenigssee())
        .unwrap()
        .for_each(|element| match element {
            osmpbf::Element::Node(n) => {
                direct.insert(n.id(), (n.lat(), n.lon()));
            }
            osmpbf::Element::DenseNode(n) => {
                direct.insert(n.id(), (n.lat(), n.lon()));
            }
            _ => {}
        })
        .unwrap();
    assert_eq!(direct.len(), data.nodes.len());
    for (id, (lat, lon)) in direct {
        let node = &data.nodes[&id];
        // bit-identical, not just close
        assert_eq!(
            (node.lat.to_bits(), node.lon.to_bits()),
            (lat.to_bits(), lon.to_bits()),
            "node {id}"
        );
    }
}

#[test]
fn koenigssee_fixture_reads_whole() {
    // `osmium fileinfo -e tests/fixtures/osm/koenigssee.osm.pbf`
    const NODES: usize = 4211;
    const WAYS: usize = 123;
    const RELATIONS: usize = 5;
    let (data, _) = read_copy(&koenigssee()).unwrap();
    assert_eq!(
        (data.nodes.len(), data.ways.len(), data.relations.len()),
        (NODES, WAYS, RELATIONS)
    );
}

#[test]
fn damaged_copy_is_an_error_naming_the_file() {
    let bytes = std::fs::read(koenigssee()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("half.osm.pbf");
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    match read_copy(&path) {
        Err(OsmError::File { path: named, .. }) => assert_eq!(named, path),
        other => panic!("expected a file error, got {other:?}"),
    }
}

#[test]
fn missing_file_is_an_error_naming_the_file() {
    let path = PathBuf::from("/nonexistent/naves/none.osm.pbf");
    assert!(matches!(
        read_copy(&path),
        Err(OsmError::File { path: named, .. }) if named == path
    ));
    assert!(matches!(read_header(&path), Err(OsmError::File { .. })));
}

#[test]
fn not_a_pbf_is_an_error() {
    assert!(read_copy_from_bytes(b"this is not a pbf file at all").is_err());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.osm.pbf");
    std::fs::write(&path, b"plain text, not a pbf").unwrap();
    assert!(matches!(read_copy(&path), Err(OsmError::File { .. })));
}

#[test]
fn header_of_an_extract_without_timestamp_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.osm.pbf");
    std::fs::write(&path, written(&sample(), &PbfHeader::default())).unwrap();
    let header = read_header(&path).unwrap();
    assert_eq!(header.replication_timestamp, None);
    assert_eq!(header.bbox, None);
}
