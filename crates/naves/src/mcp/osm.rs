// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The OSM tools: the arguments, the outcome of an import and the JSON of the features of the project's copy.
//! Coordinates are map metres from the south-west corner, rounded to 0.01 m.

use std::collections::BTreeMap;

use naves_core::heightmap::MapGeo;
use naves_core::osmkind::{ElementRef, Kind, index};
use naves_export::osm_import::{ImportOutcome, ImportReport};
use naves_formats::osm::{MemberType, OsmData};
use rmcp::schemars;
use serde::Deserialize;
use serde_json::{Value, json};

use super::roads::touches;

/// How many features one page of `osm_features` holds.
pub const PAGE_SIZE: usize = 200;

/// Arguments of `osm_import`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ImportParams {
    /// Read the extracts again and replace the copy (default false: only add what the copy lacks). A refresh
    /// can change what edits in edits/ways.toml refer to; `changed_edits` lists those.
    #[serde(default)]
    pub refresh: bool,
}

/// Arguments of `osm_features`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FeaturesParams {
    /// The kind of feature, an id from `osm_kinds` (for example `building` or `waterway`).
    pub kind: String,
    /// West edge in map metres.
    pub x0: f64,
    /// South edge in map metres.
    pub y0: f64,
    /// East edge in map metres.
    pub x1: f64,
    /// North edge in map metres.
    pub y1: f64,
    /// Which page, counting from 0 (default 0); a page holds 200 features.
    pub page: Option<u32>,
}

/// The JSON of what an import did.
#[must_use]
pub fn outcome_json(report: &ImportReport) -> Value {
    let (name, added, changed): (&str, _, &[String]) = match &report.outcome {
        ImportOutcome::Created(added) => ("created", Some(added), &[]),
        ImportOutcome::Extended(added) => ("extended", Some(added), &[]),
        ImportOutcome::UpToDate => ("up_to_date", None, &[]),
        ImportOutcome::Refreshed {
            added,
            changed_edits,
        } => ("refreshed", Some(added), changed_edits),
    };
    json!({
        "outcome": name,
        "nodes": added.map_or(0, |a| a.nodes),
        "ways": added.map_or(0, |a| a.ways),
        "relations": added.map_or(0, |a| a.relations),
        "changed_edits": changed,
        "warnings": report.warnings,
    })
}

/// The kinds of the tool `osm_kinds` as `{kind_id: count}`.
#[must_use]
pub fn kinds_json(counts: &BTreeMap<&'static str, naves_export::osm_report::KindStat>) -> Value {
    Value::Object(
        counts
            .iter()
            .map(|(k, s)| ((*k).to_string(), json!(s.count)))
            .collect(),
    )
}

/// The message of an unknown kind: it lists the known ids.
#[must_use]
pub fn unknown_kind(id: &str) -> String {
    let known: Vec<&str> = Kind::ALL.iter().map(|k| k.id()).collect();
    format!("unknown kind {id:?}; the kinds are: {}", known.join(", "))
}

fn centimetres(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// The positions of the nodes the data holds, in map metres; a point that cannot be projected is left out.
fn project_all(frame: &MapGeo, nodes: impl Iterator<Item = (f64, f64)>) -> Vec<(f64, f64)> {
    nodes
        .filter_map(|(lat, lon)| frame.to_map(lat, lon).ok())
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .collect()
}

/// The points of an element in map metres: a node's position, a way's nodes, the points of the members of a
/// relation (ways one level deep).
fn points_of(data: &OsmData, frame: &MapGeo, element: ElementRef) -> Vec<(f64, f64)> {
    let node = |id: &i64| data.nodes.get(id).map(|n| (n.lat, n.lon));
    let way = |id: &i64| -> Vec<(f64, f64)> {
        data.ways
            .get(id)
            .map(|w| project_all(frame, w.nodes.iter().filter_map(node)))
            .unwrap_or_default()
    };
    match element {
        ElementRef::Node(id) => project_all(frame, node(&id).into_iter()),
        ElementRef::Way(id) => way(&id),
        ElementRef::Relation(id) => {
            let Some(relation) = data.relations.get(&id) else {
                return Vec::new();
            };
            relation
                .members
                .iter()
                .flat_map(|m| match m.kind {
                    MemberType::Node => project_all(frame, node(&m.id).into_iter()),
                    MemberType::Way => way(&m.id),
                    MemberType::Relation => Vec::new(),
                })
                .collect()
        }
    }
}

/// Whether the bounding box of the points overlaps the rectangle.
fn box_overlaps(points: &[(f64, f64)], rect: (f64, f64, f64, f64)) -> bool {
    let (x0, y0, x1, y1) = rect;
    let Some(&first) = points.first() else {
        return false;
    };
    let (mut low, mut high) = (first, first);
    for &(x, y) in points {
        low = (low.0.min(x), low.1.min(y));
        high = (high.0.max(x), high.1.max(y));
    }
    low.0 <= x1 && high.0 >= x0 && low.1 <= y1 && high.1 >= y0
}

fn id_of(element: ElementRef) -> String {
    match element {
        ElementRef::Node(id) => format!("n{id}"),
        ElementRef::Way(id) => format!("w{id}"),
        ElementRef::Relation(id) => format!("r{id}"),
    }
}

fn tags_of(data: &OsmData, element: ElementRef) -> Option<&BTreeMap<String, String>> {
    match element {
        ElementRef::Node(id) => data.nodes.get(&id).map(|e| &e.tags),
        ElementRef::Way(id) => data.ways.get(&id).map(|e| &e.tags),
        ElementRef::Relation(id) => data.relations.get(&id).map(|e| &e.tags),
    }
}

/// One page of the features of `kind` that touch the rectangle: `{"features": [{"id", "tags", "points"}],
/// "page", "more"}`. Features come in the order of [`index`] (nodes, ways, relations, each by id).
#[must_use]
pub fn features_json(
    data: &OsmData,
    frame: &MapGeo,
    kind: Kind,
    rect: (f64, f64, f64, f64),
    page: u32,
) -> Value {
    let skip = usize::try_from(page)
        .ok()
        .and_then(|p| p.checked_mul(PAGE_SIZE))
        .unwrap_or(usize::MAX);
    let elements = index(data).remove(&kind).unwrap_or_default();
    let mut matching = elements.into_iter().filter_map(|element| {
        let points = points_of(data, frame, element);
        let hit = match element {
            ElementRef::Relation(_) => box_overlaps(&points, rect),
            _ => touches(&points, rect),
        };
        hit.then_some((element, points))
    });
    let features: Vec<Value> = matching
        .by_ref()
        .skip(skip)
        .take(PAGE_SIZE)
        .map(|(element, points)| {
            let points: Vec<Value> = if matches!(element, ElementRef::Relation(_)) {
                Vec::new()
            } else {
                points
                    .iter()
                    .map(|&(x, y)| json!([centimetres(x), centimetres(y)]))
                    .collect()
            };
            json!({"id": id_of(element), "tags": tags_of(data, element), "points": points})
        })
        .collect();
    let more = matching.next().is_some();
    json!({"features": features, "page": page, "more": more})
}

#[cfg(test)]
mod tests {
    use naves_core::osmcopy::Added;
    use naves_core::project::Project;
    use naves_formats::osm::{Member, Node, Relation, Way};

    use super::*;

    fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    /// A wood as a way and as an area relation around the centre of a 1000 m map, and a node outside the map.
    fn woods() -> (OsmData, MapGeo) {
        let project = Project::new("T", 47.585, 12.965, 2000.0);
        let frame = MapGeo::new(&project).unwrap();
        let mut data = OsmData::default();
        let (d_lat, d_lon) = (0.0009, 0.0013);
        for (id, lat, lon) in [
            (1, 47.585 - d_lat, 12.965 - d_lon),
            (2, 47.585 - d_lat, 12.965 + d_lon),
            (3, 47.585 + d_lat, 12.965 + d_lon),
            (4, 47.585 + d_lat, 12.965 - d_lon),
        ] {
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
        data.ways.insert(
            10,
            Way {
                id: 10,
                nodes: vec![1, 2, 3, 4, 1],
                tags: tags(&[("natural", "wood")]),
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
                        role: "outer".into(),
                    },
                    // a member that the data does not hold, a node and a relation: no point from them
                    Member {
                        kind: MemberType::Way,
                        id: 99,
                        role: "inner".into(),
                    },
                    Member {
                        kind: MemberType::Node,
                        id: 1,
                        role: String::new(),
                    },
                    Member {
                        kind: MemberType::Relation,
                        id: 21,
                        role: String::new(),
                    },
                ],
                tags: tags(&[("type", "multipolygon"), ("natural", "wood")]),
            },
        );
        (data, frame)
    }

    #[test]
    fn a_relation_is_listed_without_points_and_a_way_with_them() {
        let (data, frame) = woods();
        let rect = (0.0, 0.0, 1000.0, 1000.0);
        let page = features_json(&data, &frame, Kind::Woodland, rect, 0);
        let features = page["features"].as_array().unwrap();
        let ids: Vec<&str> = features.iter().map(|f| f["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["w10", "r20"], "{page}");
        assert!(features[0]["points"].as_array().unwrap().len() >= 4);
        assert_eq!(features[1]["points"], json!([]), "relations have no points");
        assert_eq!(features[1]["tags"]["type"], "multipolygon");
        assert_eq!(page["more"], false);
        // a rectangle that misses the wood lists nothing; a page past the end too
        let away = features_json(
            &data,
            &frame,
            Kind::Woodland,
            (900.0, 900.0, 990.0, 990.0),
            0,
        );
        assert!(away["features"].as_array().unwrap().is_empty(), "{away}");
        let past = features_json(&data, &frame, Kind::Woodland, rect, u32::MAX);
        assert_eq!(past["features"], json!([]));
        assert_eq!(past["more"], false);
    }

    #[test]
    fn an_element_with_no_data_has_no_points() {
        let (mut data, frame) = woods();
        data.ways.remove(&10);
        data.relations.remove(&20);
        // the way's nodes are gone from the data as well: a feature that touches nothing is not listed
        let page = features_json(&data, &frame, Kind::Woodland, (0.0, 0.0, 1000.0, 1000.0), 0);
        assert_eq!(page["features"], json!([]));
        assert_eq!(points_of(&data, &frame, ElementRef::Way(10)).len(), 0);
        assert_eq!(points_of(&data, &frame, ElementRef::Relation(20)).len(), 0);
        assert_eq!(points_of(&data, &frame, ElementRef::Node(77)).len(), 0);
        assert_eq!(points_of(&data, &frame, ElementRef::Node(1)).len(), 1);
    }

    #[test]
    fn the_outcome_json_names_every_outcome_with_its_warnings() {
        let added = Added {
            nodes: 3,
            ways: 2,
            relations: 1,
        };
        let report = |outcome| ImportReport {
            outcome,
            warnings: vec!["careful".to_string()],
        };
        let created = outcome_json(&report(ImportOutcome::Created(added)));
        assert_eq!(created["outcome"], "created");
        assert_eq!(created["nodes"], 3);
        assert_eq!(created["warnings"], json!(["careful"]));
        let extended = outcome_json(&report(ImportOutcome::Extended(added)));
        assert_eq!(extended["outcome"], "extended");
        let up = outcome_json(&report(ImportOutcome::UpToDate));
        assert_eq!(
            (up["outcome"].as_str(), up["ways"].as_u64()),
            (Some("up_to_date"), Some(0))
        );
        let refreshed = outcome_json(&report(ImportOutcome::Refreshed {
            added,
            changed_edits: vec!["w1".to_string(), "n2".to_string()],
        }));
        assert_eq!(refreshed["changed_edits"], json!(["w1", "n2"]));
    }

    #[test]
    fn the_unknown_kind_message_lists_every_kind() {
        let message = unknown_kind("spaceport");
        for kind in Kind::ALL {
            assert!(message.contains(kind.id()), "{}: {message}", kind.id());
        }
    }
}
