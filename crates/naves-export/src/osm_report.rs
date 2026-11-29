// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a build says about the project's OSM copy: the features on the map per kind, the dates of the imports for
//! the credits, and the notices about extracts that changed since the import.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use naves_core::heightmap::MapGeo;
use naves_core::landcover::GeoWindow;
use naves_core::osmcopy::{ImportRecord, Manifest, sha256_hex_of_file};
use naves_core::osmkind::{ElementRef, Kind, index};
use naves_core::project::Project;
use naves_core::projection::ProjectionError;
use naves_core::validate::{Rule, Violation};
use naves_formats::osm::{MemberType, OsmData};

/// What the map has of one kind of feature.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct KindStat {
    /// Elements of the kind that touch the map.
    pub count: usize,
    /// Length of the ways in map kilometres, for the kinds that are lines.
    pub length_km: Option<f64>,
    /// Area of the closed ways in map square kilometres, for the kinds that are areas. Area relations are
    /// counted but have no area here (assembling their rings is not done for the report).
    pub area_km2: Option<f64>,
}

/// What the build reports about the OSM copy it read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OsmSummary {
    /// Per kind (its `id`), what touches the map.
    pub kinds: BTreeMap<&'static str, KindStat>,
    /// The imports the copy is made of.
    pub imports: Vec<ImportRecord>,
}

#[derive(Clone, Copy, PartialEq)]
enum Measure {
    Length,
    Area,
    Nothing,
}

fn measure_of(kind: Kind) -> Measure {
    match kind {
        Kind::Road
        | Kind::Path
        | Kind::Railway
        | Kind::Waterway
        | Kind::Piste
        | Kind::TreeLine
        | Kind::Barrier
        | Kind::Power
        | Kind::Aerialway => Measure::Length,
        Kind::Lot
        | Kind::WaterArea
        | Kind::Ground
        | Kind::Woodland
        | Kind::Settlement
        | Kind::Building
        | Kind::Platform => Measure::Area,
        Kind::RailPoint | Kind::WaterPoint | Kind::Tree | Kind::Place | Kind::PointObject => {
            Measure::Nothing
        }
    }
}

fn touches(window: GeoWindow, points: &[(f64, f64)]) -> bool {
    let mut it = points.iter();
    let Some(&(lat, lon)) = it.next() else {
        return false;
    };
    let (mut s, mut n, mut w, mut e) = (lat, lat, lon, lon);
    for &(lat, lon) in it {
        s = s.min(lat);
        n = n.max(lat);
        w = w.min(lon);
        e = e.max(lon);
    }
    s <= window.north && n >= window.south && w <= window.east && e >= window.west
}

/// The positions (lat, lon) of the nodes of an element that the data holds.
fn points_of(data: &OsmData, element: ElementRef) -> Vec<(f64, f64)> {
    let node = |id: &i64| data.nodes.get(id).map(|n| (n.lat, n.lon));
    match element {
        ElementRef::Node(id) => node(&id).into_iter().collect(),
        ElementRef::Way(id) => data
            .ways
            .get(&id)
            .map(|w| w.nodes.iter().filter_map(node).collect())
            .unwrap_or_default(),
        ElementRef::Relation(id) => {
            let Some(relation) = data.relations.get(&id) else {
                return Vec::new();
            };
            let mut points = Vec::new();
            for m in &relation.members {
                match m.kind {
                    MemberType::Node => points.extend(node(&m.id)),
                    MemberType::Way => {
                        points.extend(points_of(data, ElementRef::Way(m.id)));
                    }
                    MemberType::Relation => {}
                }
            }
            points
        }
    }
}

/// The way's nodes in map metres; `None` when one is missing or cannot be projected.
fn map_points(data: &OsmData, frame: &MapGeo, id: i64) -> Option<Vec<(f64, f64)>> {
    let way = data.ways.get(&id)?;
    way.nodes
        .iter()
        .map(|n| {
            let node = data.nodes.get(n)?;
            frame.to_map(node.lat, node.lon).ok()
        })
        .collect()
}

fn length_km(points: &[(f64, f64)]) -> f64 {
    points
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((b.0 - a.0).hypot(b.1 - a.1)),
            _ => None,
        })
        .sum::<f64>()
        / 1000.0
}

fn area_km2(points: &[(f64, f64)]) -> f64 {
    let twice: f64 = points
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(a.0 * b.1 - b.0 * a.1),
            _ => None,
        })
        .sum();
    twice.abs() / 2.0 / 1.0e6
}

/// Counts the features of `data` per kind that touch the map of `frame`, with length and area in map units.
///
/// # Errors
///
/// [`ProjectionError`] when the map's corners cannot be projected.
pub fn summarize(
    data: &OsmData,
    manifest: &Manifest,
    frame: &MapGeo,
) -> Result<OsmSummary, ProjectionError> {
    Ok(OsmSummary {
        kinds: count_kinds(data, frame)?,
        imports: manifest.import.clone(),
    })
}

/// The kinds of feature that touch the map of `frame` with what the map has of each (only kinds that have any).
/// This is the counting of the build report's `osm.kinds` and of the MCP tool `osm_kinds`.
///
/// # Errors
///
/// [`ProjectionError`] when the map's corners cannot be projected.
pub fn count_kinds(
    data: &OsmData,
    frame: &MapGeo,
) -> Result<BTreeMap<&'static str, KindStat>, ProjectionError> {
    let window = frame.window(0.0)?;
    let mut kinds: BTreeMap<&'static str, KindStat> = BTreeMap::new();
    for (kind, elements) in index(data) {
        let measure = measure_of(kind);
        let mut stat = KindStat {
            length_km: (measure == Measure::Length).then_some(0.0),
            area_km2: (measure == Measure::Area).then_some(0.0),
            ..KindStat::default()
        };
        for element in elements {
            if !touches(window, &points_of(data, element)) {
                continue;
            }
            stat.count += 1;
            let ElementRef::Way(id) = element else {
                continue;
            };
            let Some(points) = map_points(data, frame, id) else {
                continue;
            };
            let closed = points.len() >= 4 && points.first() == points.last();
            match measure {
                Measure::Length => {
                    stat.length_km = stat.length_km.map(|v| v + length_km(&points));
                }
                Measure::Area if closed => {
                    stat.area_km2 = stat.area_km2.map(|v| v + area_km2(&points));
                }
                _ => {}
            }
        }
        if stat.count > 0 {
            kinds.insert(kind.id(), stat);
        }
    }
    Ok(kinds)
}

impl OsmSummary {
    /// The oldest and the newest day (`YYYY-MM-DD`) of the data the copy is made of, from the extracts'
    /// replication timestamps (their modification times when there is none); `None` without any.
    #[must_use]
    pub fn dates(&self) -> Option<(String, String)> {
        let days: BTreeSet<String> = self
            .imports
            .iter()
            .flat_map(|i| i.sources.iter())
            .filter_map(|s| s.replication_timestamp.as_ref().or(s.modified.as_ref()))
            .filter_map(|t| t.get(..10))
            .map(str::to_string)
            .collect();
        Some((days.first()?.clone(), days.last()?.clone()))
    }

    /// The `osm` object of `build/report.json`: `kinds` (count, and `length_km` or `area_km2` where the kind has
    /// one) and `imports` (the newest `replication_timestamp` and `modified` of the extracts of each import, and
    /// the extracts with theirs).
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        let kinds: serde_json::Map<String, serde_json::Value> = self
            .kinds
            .iter()
            .map(|(id, stat)| {
                let mut o = serde_json::Map::new();
                o.insert("count".into(), stat.count.into());
                if let Some(v) = stat.length_km {
                    o.insert("length_km".into(), v.into());
                }
                if let Some(v) = stat.area_km2 {
                    o.insert("area_km2".into(), v.into());
                }
                ((*id).to_string(), serde_json::Value::Object(o))
            })
            .collect();
        let newest = |pick: fn(&naves_core::osmcopy::SourceRecord) -> Option<&String>,
                      i: &ImportRecord| {
            i.sources.iter().filter_map(pick).max().cloned()
        };
        let imports: Vec<serde_json::Value> = self
            .imports
            .iter()
            .map(|i| {
                serde_json::json!({
                    "replication_timestamp": newest(|s| s.replication_timestamp.as_ref(), i),
                    "modified": newest(|s| s.modified.as_ref(), i),
                    "refresh": i.refresh,
                    "sources": i.sources.iter().map(|s| serde_json::json!({
                        "path": s.path.display().to_string(),
                        "replication_timestamp": s.replication_timestamp,
                        "modified": s.modified,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        serde_json::json!({ "kinds": kinds, "imports": imports })
    }
}

/// The notices about the extracts listed in `[sources] osm`: `osm_source_changed` for each existing file whose
/// SHA-256 is not the one the copy was imported from, and `osm_sources_changed` when the list is not the list of
/// the imports. Information only: the build reads the copy either way.
#[must_use]
pub fn source_notices(
    project_dir: &std::path::Path,
    project: &Project,
    imports: &[ImportRecord],
) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut imported: BTreeMap<&PathBuf, &str> = BTreeMap::new();
    for source in imports.iter().flat_map(|i| i.sources.iter()) {
        // the newest import of a path is the one that counts
        imported.insert(&source.path, source.sha256.as_str());
    }
    for listed in &project.sources.osm {
        let Some(&was) = imported.get(listed) else {
            continue;
        };
        let full = project_dir.join(listed);
        if !full.is_file() {
            continue;
        }
        // a file that cannot be read is not a change; the next import reports it
        let Ok(now) = sha256_hex_of_file(&full) else {
            continue;
        };
        if now != was {
            out.push(Violation {
                rule: Rule::OsmSourceChanged,
                at: (0.0, 0.0),
                message: format!(
                    "The OpenStreetMap extract {} is not the file the project's copy was imported from; the map \
                     still uses the copy. Run `naves osm import --refresh` to bring the change in",
                    listed.display()
                ),
            });
        }
    }
    let listed: BTreeSet<&PathBuf> = project.sources.osm.iter().collect();
    let was: BTreeSet<&PathBuf> = imported.keys().copied().collect();
    if listed != was {
        let names = |set: &BTreeSet<&PathBuf>, other: &BTreeSet<&PathBuf>| {
            set.difference(other)
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        out.push(Violation {
            rule: Rule::OsmSourcesChanged,
            at: (0.0, 0.0),
            message: format!(
                "The extracts in [sources] osm are not the ones the project's copy was imported from (new: [{}]; \
                 no longer listed: [{}]); the map still uses the copy. Run `naves osm import --refresh` to rebuild \
                 the copy from the list as it is now",
                names(&listed, &was),
                names(&was, &listed)
            ),
        });
    }
    out
}
