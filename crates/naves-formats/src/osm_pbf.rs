// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A reproducible writer for the OSM PBF format (<https://wiki.openstreetmap.org/wiki/PBF_Format>).
//!
//! It writes exactly what the project's OSM copy needs: an `OSMHeader` blob, then `OSMData` blobs of at
//! most [`BLOCK_ELEMENTS`] elements, each holding one kind of element (dense nodes, then ways, then
//! relations, each in id order), with a string table per block and zlib at a fixed level. The same input
//! gives the same bytes: no timestamps, no user or version metadata, no hash-map order.
//!
//! Tags with an empty key are not written (they are not valid OSM).
//!
//! The protobuf encoding is done by hand (varints and length-delimited fields); no protobuf crate is used.

use std::collections::BTreeMap;
use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::osm::{MemberType, OsmData};

/// The most elements of one kind in a block.
pub const BLOCK_ELEMENTS: usize = 8000;

/// The format's limit for the uncompressed size of a blob.
const MAX_BLOB: usize = 32 * 1024 * 1024;

/// Fixed zlib level, so the bytes do not depend on a default.
const ZLIB_LEVEL: u32 = 6;

/// What goes into the header block besides the required features.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PbfHeader {
    /// The replication timestamp of the data, in seconds since the epoch.
    pub replication_timestamp: Option<i64>,
    /// The bounding box of the data as (south, west, north, east) in degrees.
    pub bbox: Option<(f64, f64, f64, f64)>,
}

/// Why a PBF file could not be written.
#[derive(Debug, thiserror::Error)]
pub enum PbfWriteError {
    /// The output could not be written.
    #[error("writing the PBF file: {0}")]
    Io(#[from] std::io::Error),
    /// Something does not fit the format's limits (a coordinate, an id delta, a block).
    #[error("{what} is too large for the PBF format")]
    TooLarge {
        /// What did not fit.
        what: &'static str,
    },
}

fn too_large(what: &'static str) -> PbfWriteError {
    PbfWriteError::TooLarge { what }
}

// ---- protobuf primitives ----

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(u8::try_from(v & 0x7f).unwrap_or(0) | 0x80);
        v >>= 7;
    }
    out.push(u8::try_from(v).unwrap_or(0));
}

/// The two's-complement bits of `v`, as protobuf writes a negative `int64`.
fn bits(v: i64) -> u64 {
    u64::from_le_bytes(v.to_le_bytes())
}

fn zigzag(v: i64) -> u64 {
    bits((v << 1) ^ (v >> 63))
}

fn field_key(out: &mut Vec<u8>, field: u32, wire: u8) {
    varint(out, (u64::from(field) << 3) | u64::from(wire));
}

fn put_varint(out: &mut Vec<u8>, field: u32, v: u64) {
    field_key(out, field, 0);
    varint(out, v);
}

fn put_bytes(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    field_key(out, field, 2);
    varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// A packed repeated field; nothing is written for an empty list.
fn put_packed(out: &mut Vec<u8>, field: u32, values: impl IntoIterator<Item = u64>) {
    let mut tmp = Vec::new();
    for v in values {
        varint(&mut tmp, v);
    }
    if !tmp.is_empty() {
        put_bytes(out, field, &tmp);
    }
}

/// The differences of consecutive values, zigzag-encoded.
fn deltas(
    values: impl IntoIterator<Item = i64>,
    what: &'static str,
) -> Result<Vec<u64>, PbfWriteError> {
    let mut prev = 0_i64;
    let mut out = Vec::new();
    for v in values {
        out.push(zigzag(v.checked_sub(prev).ok_or_else(|| too_large(what))?));
        prev = v;
    }
    Ok(out)
}

/// Degrees as integers of `1 / scale` degree, refusing non-finite values and values beyond `limit`.
fn fixed(deg: f64, scale: f64, limit: f64) -> Result<i64, PbfWriteError> {
    if !deg.is_finite() || deg.abs() > limit {
        return Err(too_large("coordinate"));
    }
    let v = (deg * scale).round();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "|deg| <= 180 and scale <= 1e9 keep the value far inside i64"
    )]
    Ok(v as i64)
}

// ---- blocks ----

/// The strings of one block; index 0 is the empty string, the rest in order of first use.
struct Strings<'a> {
    index: BTreeMap<&'a str, u32>,
    list: Vec<&'a str>,
}

impl<'a> Strings<'a> {
    fn new() -> Self {
        Strings {
            index: BTreeMap::from([("", 0)]),
            list: vec![""],
        }
    }

    fn id(&mut self, s: &'a str) -> Result<u32, PbfWriteError> {
        if let Some(&i) = self.index.get(s) {
            return Ok(i);
        }
        let i = u32::try_from(self.list.len()).map_err(|_| too_large("string table"))?;
        self.index.insert(s, i);
        self.list.push(s);
        Ok(i)
    }

    /// The tags as parallel key and value index lists. A tag with an empty key is not valid OSM (and
    /// cannot be told from the end of a node's tags in the dense encoding), so it is left out.
    fn tags(
        &mut self,
        tags: &'a BTreeMap<String, String>,
    ) -> Result<(Vec<u64>, Vec<u64>), PbfWriteError> {
        let mut keys = Vec::new();
        let mut vals = Vec::new();
        for (k, v) in tags.iter().filter(|(k, _)| !k.is_empty()) {
            keys.push(u64::from(self.id(k)?));
            vals.push(u64::from(self.id(v)?));
        }
        Ok((keys, vals))
    }
}

fn write_blob<W: Write>(out: &mut W, kind: &str, raw: &[u8]) -> Result<(), PbfWriteError> {
    if raw.len() > MAX_BLOB {
        return Err(too_large("block"));
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::new(ZLIB_LEVEL));
    z.write_all(raw)?;
    let compressed = z.finish()?;
    let mut blob = Vec::new();
    put_varint(&mut blob, 2, raw.len() as u64);
    put_bytes(&mut blob, 3, &compressed);
    let mut header = Vec::new();
    put_bytes(&mut header, 1, kind.as_bytes());
    put_varint(&mut header, 3, blob.len() as u64);
    let header_len = u32::try_from(header.len()).map_err(|_| too_large("blob header"))?;
    out.write_all(&header_len.to_be_bytes())?;
    out.write_all(&header)?;
    out.write_all(&blob)?;
    Ok(())
}

/// A `PrimitiveBlock` holding one group.
fn primitive_block(strings: &Strings<'_>, group: &[u8]) -> Vec<u8> {
    let mut table = Vec::new();
    for s in &strings.list {
        put_bytes(&mut table, 1, s.as_bytes());
    }
    let mut block = Vec::new();
    put_bytes(&mut block, 1, &table);
    put_bytes(&mut block, 2, group);
    block
}

fn header_block(header: &PbfHeader) -> Result<Vec<u8>, PbfWriteError> {
    let mut block = Vec::new();
    if let Some((south, west, north, east)) = header.bbox {
        let mut bbox = Vec::new();
        put_varint(&mut bbox, 1, zigzag(fixed(west, 1e9, 180.0)?));
        put_varint(&mut bbox, 2, zigzag(fixed(east, 1e9, 180.0)?));
        put_varint(&mut bbox, 3, zigzag(fixed(north, 1e9, 90.0)?));
        put_varint(&mut bbox, 4, zigzag(fixed(south, 1e9, 90.0)?));
        put_bytes(&mut block, 1, &bbox);
    }
    put_bytes(&mut block, 4, b"OsmSchema-V0.6");
    put_bytes(&mut block, 4, b"DenseNodes");
    put_bytes(&mut block, 16, b"naves");
    if let Some(t) = header.replication_timestamp {
        put_varint(&mut block, 32, bits(t));
    }
    Ok(block)
}

/// Writes `data` as an OSM PBF file.
///
/// Coordinates are stored at the default granularity (100 nanodegrees, 1e-7 degrees); a coordinate that
/// is not finite or outside the range of latitude and longitude is [`PbfWriteError::TooLarge`].
///
/// # Errors
/// Fails when the output cannot be written or something does not fit the format's limits.
pub fn write_pbf<W: Write>(
    data: &OsmData,
    header: &PbfHeader,
    mut out: W,
) -> Result<(), PbfWriteError> {
    write_blob(&mut out, "OSMHeader", &header_block(header)?)?;

    let nodes: Vec<_> = data.nodes.values().collect();
    for chunk in nodes.chunks(BLOCK_ELEMENTS) {
        let mut strings = Strings::new();
        let mut keys_vals = Vec::new();
        let mut any_tags = false;
        for n in chunk {
            let (keys, vals) = strings.tags(&n.tags)?;
            for (k, v) in keys.into_iter().zip(vals) {
                keys_vals.extend([k, v]);
                any_tags = true;
            }
            keys_vals.push(0);
        }
        let mut dense = Vec::new();
        put_packed(
            &mut dense,
            1,
            deltas(chunk.iter().map(|n| n.id), "node id")?,
        );
        let lats = chunk
            .iter()
            .map(|n| fixed(n.lat, 1e7, 90.0))
            .collect::<Result<Vec<_>, _>>()?;
        let lons = chunk
            .iter()
            .map(|n| fixed(n.lon, 1e7, 180.0))
            .collect::<Result<Vec<_>, _>>()?;
        put_packed(&mut dense, 8, deltas(lats, "latitude")?);
        put_packed(&mut dense, 9, deltas(lons, "longitude")?);
        if any_tags {
            put_packed(&mut dense, 10, keys_vals);
        }
        let mut group = Vec::new();
        put_bytes(&mut group, 2, &dense);
        write_blob(&mut out, "OSMData", &primitive_block(&strings, &group))?;
    }

    let ways: Vec<_> = data.ways.values().collect();
    for chunk in ways.chunks(BLOCK_ELEMENTS) {
        let mut strings = Strings::new();
        let mut group = Vec::new();
        for w in chunk {
            let (keys, vals) = strings.tags(&w.tags)?;
            let mut way = Vec::new();
            put_varint(&mut way, 1, bits(w.id));
            put_packed(&mut way, 2, keys);
            put_packed(&mut way, 3, vals);
            put_packed(
                &mut way,
                8,
                deltas(w.nodes.iter().copied(), "node reference")?,
            );
            put_bytes(&mut group, 3, &way);
        }
        write_blob(&mut out, "OSMData", &primitive_block(&strings, &group))?;
    }

    let relations: Vec<_> = data.relations.values().collect();
    for chunk in relations.chunks(BLOCK_ELEMENTS) {
        let mut strings = Strings::new();
        let mut group = Vec::new();
        for r in chunk {
            let (keys, vals) = strings.tags(&r.tags)?;
            let mut roles = Vec::new();
            for m in &r.members {
                roles.push(u64::from(strings.id(&m.role)?));
            }
            let mut rel = Vec::new();
            put_varint(&mut rel, 1, bits(r.id));
            put_packed(&mut rel, 2, keys);
            put_packed(&mut rel, 3, vals);
            put_packed(&mut rel, 8, roles);
            put_packed(
                &mut rel,
                9,
                deltas(r.members.iter().map(|m| m.id), "member id")?,
            );
            put_packed(
                &mut rel,
                10,
                r.members.iter().map(|m| match m.kind {
                    MemberType::Node => 0,
                    MemberType::Way => 1,
                    MemberType::Relation => 2,
                }),
            );
            put_bytes(&mut group, 4, &rel);
        }
        write_blob(&mut out, "OSMData", &primitive_block(&strings, &group))?;
    }
    Ok(())
}
