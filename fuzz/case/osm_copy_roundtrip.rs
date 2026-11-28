// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// One case of the `osm_copy_roundtrip` fuzz target, shared (with `include!`) by the target and by the seed
// test in `crates/naves-core/tests/fuzz_seeds.rs`, so that the two cannot drift apart.
//
// The input bytes are read as a little recipe: a byte count of nodes, ways and relations (at most 1000
// elements in all), then the values of the elements. A model is built, written as PBF, read back with
// `osmpbf` and compared. Running out of bytes ends the model; the case then uses what it has.

mod osm_copy_roundtrip_case {
    use std::collections::BTreeMap;

    use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
    use naves_formats::osm_pbf::{PbfHeader, PbfWriteError, write_pbf};
    use osmpbf::{Element, ElementReader, RelMemberType};

    struct Cursor<'a>(&'a [u8]);

    impl Cursor<'_> {
        fn byte(&mut self) -> Option<u8> {
            let (&b, rest) = self.0.split_first()?;
            self.0 = rest;
            Some(b)
        }

        fn i64(&mut self) -> Option<i64> {
            let mut b = [0_u8; 8];
            for x in &mut b {
                *x = self.byte()?;
            }
            Some(i64::from_le_bytes(b))
        }

        fn u32(&mut self) -> Option<u32> {
            let mut b = [0_u8; 4];
            for x in &mut b {
                *x = self.byte()?;
            }
            Some(u32::from_le_bytes(b))
        }

        /// A string of at most 64 bytes (lossy UTF-8), non-empty if `non_empty`.
        fn string(&mut self, non_empty: bool) -> Option<String> {
            let len = usize::from(self.byte()? % 65);
            let len = if non_empty { len.max(1) } else { len };
            let mut b = Vec::new();
            for _ in 0..len {
                b.push(self.byte()?);
            }
            Some(String::from_utf8_lossy(&b).into_owned())
        }

        fn tags(&mut self) -> Option<BTreeMap<String, String>> {
            let n = self.byte()? % 4;
            let mut tags = BTreeMap::new();
            for _ in 0..n {
                let k = self.string(true)?;
                let v = self.string(false)?;
                tags.insert(k, v);
            }
            Some(tags)
        }

        /// A coordinate in the range of latitude or longitude (the writer rounds it to 1e-7 degrees).
        fn degrees(&mut self, limit: f64) -> Option<f64> {
            let unit = f64::from(self.u32()?) / f64::from(u32::MAX);
            Some((unit * 2.0 - 1.0) * limit)
        }
    }

    fn build(c: &mut Cursor<'_>) -> Option<OsmData> {
        let mut data = OsmData::default();
        let counts = [c.byte()?, c.byte()?, c.byte()?];
        let mut budget = 1000_usize;
        for _ in 0..counts[0] {
            budget = budget.checked_sub(1)?;
            let id = c.i64()?;
            let node = Node {
                id,
                lat: c.degrees(90.0)?,
                lon: c.degrees(180.0)?,
                tags: c.tags()?,
            };
            data.nodes.insert(id, node);
        }
        for _ in 0..counts[1] {
            budget = budget.checked_sub(1)?;
            let id = c.i64()?;
            let mut nodes = Vec::new();
            for _ in 0..c.byte()? % 20 {
                nodes.push(c.i64()?);
            }
            data.ways.insert(
                id,
                Way {
                    id,
                    nodes,
                    tags: c.tags()?,
                },
            );
        }
        for _ in 0..counts[2] {
            budget = budget.checked_sub(1)?;
            let id = c.i64()?;
            let mut members = Vec::new();
            for _ in 0..c.byte()? % 10 {
                let kind = match c.byte()? % 3 {
                    0 => MemberType::Node,
                    1 => MemberType::Way,
                    _ => MemberType::Relation,
                };
                members.push(Member {
                    kind,
                    id: c.i64()?,
                    role: c.string(false)?,
                });
            }
            data.relations.insert(
                id,
                Relation {
                    id,
                    members,
                    tags: c.tags()?,
                },
            );
        }
        Some(data)
    }

    fn read_back(bytes: &[u8]) -> Result<OsmData, String> {
        fn tags<'a>(it: impl Iterator<Item = (&'a str, &'a str)>) -> BTreeMap<String, String> {
            it.map(|(k, v)| (k.to_string(), v.to_string())).collect()
        }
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
                            tags: tags(n.tags()),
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
                            tags: tags(n.tags()),
                        },
                    );
                }
                Element::Way(w) => {
                    data.ways.insert(
                        w.id(),
                        Way {
                            id: w.id(),
                            nodes: w.refs().collect(),
                            tags: tags(w.tags()),
                        },
                    );
                }
                Element::Relation(r) => {
                    let members = r
                        .members()
                        .map(|m| Member {
                            kind: match m.member_type {
                                RelMemberType::Node => MemberType::Node,
                                RelMemberType::Way => MemberType::Way,
                                RelMemberType::Relation => MemberType::Relation,
                            },
                            id: m.member_id,
                            role: m.role().unwrap_or("<bad role>").to_string(),
                        })
                        .collect();
                    data.relations.insert(
                        r.id(),
                        Relation {
                            id: r.id(),
                            members,
                            tags: tags(r.tags()),
                        },
                    );
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(data)
    }

    /// `None` if the input is not a case; `Some(false)` if the writer refused the model (an id difference
    /// that overflows); `Some(true)` if it was written, read back and found equal. Panics (the fuzz
    /// finding) if the read-back differs.
    pub fn run(data: &[u8]) -> Option<bool> {
        let model = build(&mut Cursor(data))?;
        let mut bytes = Vec::new();
        match write_pbf(&model, &PbfHeader::default(), &mut bytes) {
            Ok(()) => {}
            Err(PbfWriteError::TooLarge { .. }) => return Some(false),
            Err(e) => panic!("{e}"),
        }
        let mut again = Vec::new();
        write_pbf(&model, &PbfHeader::default(), &mut again).unwrap();
        assert_eq!(bytes, again, "output differs between two writes");
        let back = read_back(&bytes).unwrap_or_else(|e| panic!("read back: {e}"));
        assert_eq!(
            model.nodes.keys().collect::<Vec<_>>(),
            back.nodes.keys().collect::<Vec<_>>()
        );
        for (id, n) in &model.nodes {
            let Some(b) = back.nodes.get(id) else {
                panic!("node {id} missing after read back");
            };
            assert!((b.lat - n.lat).abs() < 1e-7 && (b.lon - n.lon).abs() < 1e-7);
            assert_eq!(b.tags, n.tags);
        }
        assert_eq!(model.ways, back.ways);
        assert_eq!(model.relations, back.relations);
        Some(true)
    }
}
