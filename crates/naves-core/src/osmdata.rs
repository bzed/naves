// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading a whole `.osm.pbf` file into [`OsmData`]: the project's own OSM copy.
//!
//! Unlike [`crate::osm::read_land`] this keeps every node, way and relation with all its tags. It is meant for
//! small files (the copy of a project is about 2 MB); a country extract would not fit. The decoder runs
//! under the guard of the `osm` module, so a damaged file is an error and not a panic. Changeset, user,
//! version and timestamp of the elements are not read.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
use naves_formats::osm_pbf::PbfHeader;
use osmpbf::{BlobDecode, BlobReader, Element, ElementReader, RelMemberType};

use crate::osm::{OsmError, guarded};

fn file_error(path: &Path, source: OsmError) -> OsmError {
    OsmError::File {
        path: path.to_path_buf(),
        source: Box::new(source),
    }
}

/// Nanodegrees to degrees; one division, so a coordinate at the writer's 1e-7 granularity comes back as the
/// nearest f64 to its decimal value (multiplying by 1e-9 would be off in the last bit).
#[expect(
    clippy::cast_precision_loss,
    reason = "coordinates are at most 180e9 nanodegrees, far below 2^53"
)]
fn nano_to_degrees(nano: i64) -> f64 {
    nano as f64 / 1e9
}

fn tag_map<'a>(tags: impl Iterator<Item = (&'a str, &'a str)>) -> BTreeMap<String, String> {
    tags.map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn relation_members(relation: &osmpbf::Relation<'_>) -> Result<Vec<Member>, OsmError> {
    relation
        .members()
        .map(|m| {
            let kind = match m.member_type {
                RelMemberType::Node => MemberType::Node,
                RelMemberType::Way => MemberType::Way,
                RelMemberType::Relation => MemberType::Relation,
            };
            let role = m.role().map_err(OsmError::Pbf)?.to_string();
            Ok(Member {
                kind,
                id: m.member_id,
                role,
            })
        })
        .collect()
}

fn read_elements<R: std::io::Read + Send>(reader: ElementReader<R>) -> Result<OsmData, OsmError> {
    let mut data = OsmData::default();
    let mut failure: Option<OsmError> = None;
    reader.for_each(|element| match element {
        Element::Node(n) => {
            data.nodes.insert(
                n.id(),
                Node {
                    id: n.id(),
                    lat: nano_to_degrees(n.nano_lat()),
                    lon: nano_to_degrees(n.nano_lon()),
                    tags: tag_map(n.tags()),
                },
            );
        }
        Element::DenseNode(n) => {
            data.nodes.insert(
                n.id(),
                Node {
                    id: n.id(),
                    lat: nano_to_degrees(n.nano_lat()),
                    lon: nano_to_degrees(n.nano_lon()),
                    tags: tag_map(n.tags()),
                },
            );
        }
        Element::Way(w) => {
            data.ways.insert(
                w.id(),
                Way {
                    id: w.id(),
                    nodes: w.refs().collect(),
                    tags: tag_map(w.tags()),
                },
            );
        }
        Element::Relation(r) => match relation_members(&r) {
            Ok(members) => {
                data.relations.insert(
                    r.id(),
                    Relation {
                        id: r.id(),
                        members,
                        tags: tag_map(r.tags()),
                    },
                );
            }
            Err(e) => {
                failure.get_or_insert(e);
            }
        },
    })?;
    match failure {
        Some(e) => Err(e),
        None => Ok(data),
    }
}

fn header_of<R: std::io::Read + Send>(mut blobs: BlobReader<R>) -> Result<PbfHeader, OsmError> {
    let Some(first) = blobs.next() else {
        return Ok(PbfHeader::default());
    };
    match first?.decode()? {
        BlobDecode::OsmHeader(block) => Ok(PbfHeader {
            replication_timestamp: block.osmosis_replication_timestamp(),
            bbox: block.bbox().map(|b| (b.bottom, b.left, b.top, b.right)),
        }),
        _ => Err(OsmError::Malformed(
            "the first block is not an OSM header".to_string(),
        )),
    }
}

/// Reads the header of a `.osm.pbf` file: the replication timestamp and the bounding box, from the first block only.
///
/// # Errors
///
/// [`OsmError::File`] when the file cannot be read or does not start with an OSM header.
pub fn read_header(path: &Path) -> Result<PbfHeader, OsmError> {
    guarded(|| header_of(BlobReader::from_path(path)?)).map_err(|e| file_error(path, e))
}

/// Reads a whole `.osm.pbf` file into memory, with its header.
///
/// # Errors
///
/// [`OsmError::File`], naming `path`, when the file cannot be read or is damaged.
pub fn read_copy(path: &Path) -> Result<(OsmData, PbfHeader), OsmError> {
    guarded(|| {
        let header = header_of(BlobReader::from_path(path)?)?;
        let data = read_elements(ElementReader::from_path(path)?)?;
        Ok((data, header))
    })
    .map_err(|e| file_error(path, e))
}

/// Like [`read_copy`] for data that is already in memory (the entry point of the fuzz target).
///
/// # Errors
///
/// [`OsmError::Pbf`] or [`OsmError::Malformed`] for damaged data.
pub fn read_copy_from_bytes(bytes: &[u8]) -> Result<(OsmData, PbfHeader), OsmError> {
    guarded(|| {
        let header = header_of(BlobReader::new(Cursor::new(bytes)))?;
        let data = read_elements(ElementReader::new(Cursor::new(bytes)))?;
        Ok((data, header))
    })
}
