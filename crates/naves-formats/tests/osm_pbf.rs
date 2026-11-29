// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The OSM model and its PBF writer, read back with `osmpbf`.

#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

use std::collections::BTreeMap;
use std::fmt::Write as _;

use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
use naves_formats::osm_pbf::{PbfHeader, PbfWriteError, write_pbf};
use osmpbf::{BlobDecode, BlobReader, Element, ElementReader, RelMemberType};

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

fn node(id: i64, lat: f64, lon: f64, t: &[(&str, &str)]) -> Node {
    Node {
        id,
        lat,
        lon,
        tags: tags(t),
    }
}

fn write(data: &OsmData, header: &PbfHeader) -> Vec<u8> {
    let mut out = Vec::new();
    write_pbf(data, header, &mut out).unwrap();
    out
}

fn collect_tags<'a>(it: impl Iterator<Item = (&'a str, &'a str)>) -> BTreeMap<String, String> {
    it.map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn read_back(bytes: &[u8]) -> OsmData {
    let mut data = OsmData::default();
    ElementReader::new(bytes)
        .for_each(|element| match element {
            Element::Node(n) => {
                data.nodes.insert(
                    n.id(),
                    Node {
                        id: n.id(),
                        lat: n.lat(),
                        lon: n.lon(),
                        tags: collect_tags(n.tags()),
                    },
                );
            }
            Element::DenseNode(n) => {
                data.nodes.insert(
                    n.id(),
                    Node {
                        id: n.id(),
                        lat: n.lat(),
                        lon: n.lon(),
                        tags: collect_tags(n.tags()),
                    },
                );
            }
            Element::Way(w) => {
                data.ways.insert(
                    w.id(),
                    Way {
                        id: w.id(),
                        nodes: w.refs().collect(),
                        tags: collect_tags(w.tags()),
                    },
                );
            }
            Element::Relation(r) => {
                data.relations.insert(
                    r.id(),
                    Relation {
                        id: r.id(),
                        members: r
                            .members()
                            .map(|m| Member {
                                kind: match m.member_type {
                                    RelMemberType::Node => MemberType::Node,
                                    RelMemberType::Way => MemberType::Way,
                                    RelMemberType::Relation => MemberType::Relation,
                                },
                                id: m.member_id,
                                role: m.role().unwrap().to_string(),
                            })
                            .collect(),
                        tags: collect_tags(r.tags()),
                    },
                );
            }
        })
        .unwrap();
    data
}

fn sample() -> OsmData {
    let mut d = OsmData::default();
    for n in [
        node(
            10,
            -33.9,
            18.4,
            &[("name", "Schönau am Königssee"), ("place", "village")],
        ),
        node(11, 47.6, 12.98, &[]),
        node(12, 47.61, 12.99, &[("ele", "603")]),
    ] {
        d.nodes.insert(n.id, n);
    }
    for w in [
        Way {
            id: 100,
            nodes: vec![12, 10, 11, 12],
            tags: tags(&[("highway", "residential"), ("name", "Seestraße")]),
        },
        Way {
            id: 101,
            nodes: vec![10, 11],
            tags: BTreeMap::new(),
        },
    ] {
        d.ways.insert(w.id, w);
    }
    d.relations.insert(
        1000,
        Relation {
            id: 1000,
            members: vec![
                Member {
                    kind: MemberType::Node,
                    id: 10,
                    role: "outer".into(),
                },
                Member {
                    kind: MemberType::Way,
                    id: 100,
                    role: "inner".into(),
                },
                Member {
                    kind: MemberType::Relation,
                    id: 999,
                    role: String::new(),
                },
            ],
            tags: tags(&[("type", "multipolygon")]),
        },
    );
    d
}

#[test]
fn round_trip_keeps_every_element() {
    let data = sample();
    let back = read_back(&write(&data, &PbfHeader::default()));
    assert_eq!(back.nodes.keys().collect::<Vec<_>>(), [&10, &11, &12]);
    for (id, n) in &data.nodes {
        let b = &back.nodes[id];
        assert!((b.lat - n.lat).abs() < 1e-7, "lat of {id}");
        assert!((b.lon - n.lon).abs() < 1e-7, "lon of {id}");
        assert_eq!(b.tags, n.tags);
    }
    assert_eq!(back.ways, data.ways);
    assert_eq!(back.relations, data.relations);
}

#[test]
fn output_is_reproducible() {
    let data = sample();
    let header = PbfHeader {
        replication_timestamp: Some(5),
        bbox: Some((47.0, 12.0, 48.0, 13.0)),
    };
    assert_eq!(write(&data, &header), write(&data, &header));
}

#[test]
fn header_carries_the_replication_timestamp_and_bbox() {
    let header = PbfHeader {
        replication_timestamp: Some(1_793_391_663),
        bbox: Some((47.5, 12.5, 47.75, 13.25)),
    };
    let bytes = write(&sample(), &header);
    let blob = BlobReader::new(bytes.as_slice()).next().unwrap().unwrap();
    let BlobDecode::OsmHeader(h) = blob.decode().unwrap() else {
        panic!("first blob is not the header");
    };
    assert_eq!(h.osmosis_replication_timestamp(), Some(1_793_391_663));
    let b = h.bbox().unwrap();
    assert!((b.bottom - 47.5).abs() < 1e-9);
    assert!((b.left - 12.5).abs() < 1e-9);
    assert!((b.top - 47.75).abs() < 1e-9);
    assert!((b.right - 13.25).abs() < 1e-9);
    assert!(h.required_features().iter().any(|f| f == "DenseNodes"));
}

#[test]
fn no_timestamp_is_none() {
    let bytes = write(&sample(), &PbfHeader::default());
    let blob = BlobReader::new(bytes.as_slice()).next().unwrap().unwrap();
    let BlobDecode::OsmHeader(h) = blob.decode().unwrap() else {
        panic!("first blob is not the header");
    };
    assert_eq!(h.osmosis_replication_timestamp(), None);
    assert!(h.bbox().is_none());
}

#[test]
fn empty_data_is_a_valid_file() {
    let bytes = write(&OsmData::default(), &PbfHeader::default());
    let back = read_back(&bytes);
    assert_eq!(back, OsmData::default());
}

#[test]
fn large_input_spans_blocks() {
    let mut d = OsmData::default();
    for i in 0..20_000_i64 {
        let n = node(
            i * 3 - 5000,
            f64::from(i32::try_from(i % 1000).unwrap()) * 0.01 - 5.0,
            f64::from(i32::try_from(i % 777).unwrap()) * 0.02 - 7.0,
            &[("k", "v")],
        );
        d.nodes.insert(n.id, n);
    }
    let bytes = write(&d, &PbfHeader::default());
    let blobs = BlobReader::new(bytes.as_slice()).count();
    assert!(
        blobs >= 4,
        "header plus at least three data blocks: {blobs}"
    );
    let mut ids = Vec::new();
    ElementReader::new(bytes.as_slice())
        .for_each(|e| {
            if let Element::DenseNode(n) = e {
                ids.push(n.id());
            }
        })
        .unwrap();
    assert_eq!(ids, d.nodes.keys().copied().collect::<Vec<_>>());
}

#[test]
fn coordinates_outside_the_format_are_refused() {
    for (lat, lon) in [
        (f64::NAN, 0.0),
        (0.0, f64::INFINITY),
        (95.0, 0.0),
        (0.0, 200.0),
    ] {
        let mut d = OsmData::default();
        d.nodes.insert(1, node(1, lat, lon, &[]));
        let err = write_pbf(&d, &PbfHeader::default(), Vec::new()).unwrap_err();
        assert!(matches!(err, PbfWriteError::TooLarge { .. }), "{lat} {lon}");
    }
}

#[test]
fn merge_missing_adds_only_new_ids() {
    let mut a = sample();
    let mut b = OsmData::default();
    b.nodes.insert(10, node(10, 0.0, 0.0, &[("other", "x")]));
    b.nodes.insert(13, node(13, 1.0, 1.0, &[]));
    b.ways.insert(
        100,
        Way {
            id: 100,
            nodes: vec![],
            tags: BTreeMap::new(),
        },
    );
    b.ways.insert(
        102,
        Way {
            id: 102,
            nodes: vec![13],
            tags: BTreeMap::new(),
        },
    );
    b.relations.insert(
        2000,
        Relation {
            id: 2000,
            members: vec![],
            tags: BTreeMap::new(),
        },
    );
    assert_eq!(a.merge_missing(b), (1, 1, 1));
    assert_eq!(a.nodes[&10].tags["place"], "village");
    assert_eq!(a.nodes.len(), 4);
    assert_eq!(a.ways.len(), 3);
    assert_eq!(a.relations.len(), 2);
}

#[test]
fn tags_with_an_empty_key_are_not_written() {
    let mut d = OsmData::default();
    d.nodes
        .insert(1, node(1, 1.0, 1.0, &[("", "x"), ("a", "b")]));
    d.ways.insert(
        2,
        Way {
            id: 2,
            nodes: vec![1],
            tags: tags(&[("", "x"), ("c", "d")]),
        },
    );
    let back = read_back(&write(&d, &PbfHeader::default()));
    assert_eq!(back.nodes[&1].tags, tags(&[("a", "b")]));
    assert_eq!(back.ways[&2].tags, tags(&[("c", "d")]));
}

/// The exact bytes of a small file. This fails when the encoding or the compression drifts (a changed
/// zlib backend or level, field order, string table order). If the change is on purpose, print the new
/// bytes (temporarily add a `println!` of `hex`, run this test with `--nocapture`) and replace
/// `GOLDEN` below with them, and say in the commit message why the bytes of existing copies change.
#[test]
fn output_bytes_are_pinned() {
    const GOLDEN: &str = "0000000d0a094f534d486561646572185610471a52789c014700b8ff0a1a0880f4f6905d1080d297dc621880b6f9e1e3022080ecc3f3e102220e4f736d536368656d612d56302e36220a44656e73654e6f6465738201056e617665738002aff893d70670af1e060000000b0a074f534d44617461187c106d1a78789c016d0092ff0a3a0a000a046e616d650a16536368c3b66e617520616d204bc3b66e6967737365650a05706c6163650a0776696c6c6167650a03656c650a03363033122f122d0a03140202420dffeaa5c30280a79f8906c09a0c4a0c80f8bcaf01ff9ad833c09a0c52090102030400000506006d9022610000000b0a074f534d44617461185410481a50789ce3d2e262e062cfc84ccf284face4e22e4a2dce4c49cd2bc94ccce162c94bcc4de5e20a4e4d2d2e294a3c3c3f55484a4a802345888991598a8989c58945829989498a8d23d58949840900c66010930000000b0a074f534d44617461185010441a4c789ce352e162e06229a92c48e5e2c92dcd29c92cc8cfa94ccfcfe362cd2f2d492de262cdcccb4b2d12925192e278c12ec4c828c5c8e4c4ccccc2e0c52ab285b18d2f88998191090067920f9d";
    let header = PbfHeader {
        replication_timestamp: Some(1_793_391_663),
        bbox: Some((47.5, 12.5, 47.75, 13.25)),
    };
    let mut hex = String::new();
    for b in write(&sample(), &header) {
        write!(hex, "{b:02x}").unwrap();
    }
    assert_eq!(hex, GOLDEN);
}
