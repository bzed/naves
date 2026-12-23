// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fetching the OpenStreetMap data of a project's area from the Overpass API.
//!
//! `naves osm fetch` asks the Overpass API for every node, way and relation of the area to import (the one
//! [`import_window`] gives), writes the answer as `osm/overpass.osm.pbf`, lists it in `sources.osm` and imports it
//! into the project's own copy. A project that has extracts of its own needs none of this ([`crate::osm_import`]
//! imports them); this module is for a project that starts without any OpenStreetMap data.
//!
//! The server's answers are untrusted: the answer has a size limit, everything is parsed into our own types (an
//! element that cannot be used is left out and counted, never a panic), an answer that carries the server's remark
//! is refused because it says the data covers less than what was asked for, and nothing is written before the
//! whole answer was read.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use naves_core::landcover::GeoWindow;
use naves_core::osmcopy::{COPY_MANIFEST, COPY_PBF};
use naves_core::project::{Project, ProjectError};
use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
use naves_formats::osm_pbf::{PbfHeader, PbfWriteError, write_pbf};
use serde::Deserialize;

use crate::geotiff_write::write_atomic;
use crate::imagery_fetch::{FetchError, Limited, http_error, too_large, with_tries};
use crate::osm_import::{OsmImportError, import_window, import_with};

/// Where the Overpass API answers; the query is sent to it as the form field `data`.
pub const OVERPASS_ENDPOINT: &str = "https://overpass-api.de/api/interpreter";

/// The extract inside the project, as `sources.osm` lists it.
pub const OVERPASS_PBF: &str = "osm/overpass.osm.pbf";

/// Largest answer accepted, in bytes (the `maxsize` the query asks for).
pub const MAX_ANSWER_BYTES: u64 = 1 << 30;

/// Decimals of the degrees the query writes; the corners are rounded outwards to them, so that the answer covers
/// the whole window and the header's box covers the area the query asked for.
const QUERY_DECIMALS: i32 = 7;

/// Why a fetch failed.
#[derive(Debug, thiserror::Error)]
pub enum OsmFetchError {
    /// The request failed, an answer was too large, or a file could not be written.
    #[error(transparent)]
    Fetch(#[from] FetchError),
    /// The project cannot be read or saved.
    #[error(transparent)]
    Project(#[from] ProjectError),
    /// The answer is not the JSON of an Overpass answer.
    #[error("the answer of the Overpass API is not JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// The server says that its answer is incomplete: it ran into its limits and left data out.
    #[error("the Overpass API did not answer the whole query: {0}")]
    Remark(String),
    /// The extract cannot be written.
    #[error(transparent)]
    Write(#[from] PbfWriteError),
    /// The project's copy cannot be made from the new extract.
    #[error(transparent)]
    Import(#[from] OsmImportError),
}

/// `window` with its corners rounded outwards to the seven decimals the query writes.
#[must_use]
pub fn query_window(window: &GeoWindow) -> GeoWindow {
    let scale = 10_f64.powi(QUERY_DECIMALS);
    let down = |v: f64| (v * scale).floor() / scale;
    let up = |v: f64| (v * scale).ceil() / scale;
    GeoWindow {
        south: down(window.south),
        west: down(window.west),
        north: up(window.north),
        east: up(window.east),
    }
}

/// The Overpass query for `window`: every node, way and relation within it, and then everything those reference
/// (`>`), so a way has its nodes and a relation its members.
#[must_use]
pub fn overpass_query(window: &GeoWindow) -> String {
    let w = query_window(window);
    format!(
        "[out:json][timeout:600][maxsize:1073741824];\
         (nwr({:.7},{:.7},{:.7},{:.7}););(._;>;);out body;",
        w.south, w.west, w.north, w.east
    )
}

/// One element of an answer. Every field is optional: a real answer always has the type and the id, and an
/// element that lacks what its kind needs is left out (and counted) rather than refused.
#[derive(Debug, Deserialize)]
struct Element {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    lat: Option<f64>,
    #[serde(default)]
    lon: Option<f64>,
    #[serde(default)]
    nodes: Vec<i64>,
    #[serde(default)]
    members: Vec<RawMember>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

/// One member of a relation of an answer.
#[derive(Debug, Deserialize)]
struct RawMember {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(rename = "ref", default)]
    id: Option<i64>,
    #[serde(default)]
    role: String,
}

/// An Overpass answer.
#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(default)]
    elements: Vec<Element>,
    /// The server's own note about an answer it could not finish (a timeout, a query above its limits).
    #[serde(default)]
    remark: Option<String>,
}

/// What a member kind of an answer names, or `None` for a kind we do not know.
fn member_type(kind: Option<&str>) -> Option<MemberType> {
    match kind {
        Some("node") => Some(MemberType::Node),
        Some("way") => Some(MemberType::Way),
        Some("relation") => Some(MemberType::Relation),
        _ => None,
    }
}

/// Puts one element of an answer into `data`. Returns how many parts were left out: the whole element (no id, an
/// unknown type, a node without a position) or, for a relation, its members of unknown type or without a reference.
fn take_element(element: Element, data: &mut OsmData) -> usize {
    let Some(id) = element.id else { return 1 };
    let tags = element.tags;
    match element.kind.as_deref() {
        Some("node") => {
            let (Some(lat), Some(lon)) = (element.lat, element.lon) else {
                return 1;
            };
            data.nodes.insert(id, Node { id, lat, lon, tags });
            0
        }
        Some("way") => {
            data.ways.insert(
                id,
                Way {
                    id,
                    nodes: element.nodes,
                    tags,
                },
            );
            0
        }
        Some("relation") => {
            let mut skipped = 0;
            let mut members = Vec::with_capacity(element.members.len());
            for member in element.members {
                match (member_type(member.kind.as_deref()), member.id) {
                    (Some(kind), Some(id)) => members.push(Member {
                        kind,
                        id,
                        role: member.role,
                    }),
                    _ => skipped += 1,
                }
            }
            data.relations.insert(id, Relation { id, members, tags });
            skipped
        }
        _ => 1,
    }
}

/// The elements of an Overpass answer, and how many elements or members of it were left out because they cannot be
/// used (the brief of `naves osm fetch`: bad elements are skipped, not fatal).
///
/// # Errors
///
/// [`OsmFetchError::Json`] if the answer is not the JSON of an Overpass answer, and [`OsmFetchError::Remark`] if
/// the server says its answer is incomplete (it is then the answer of a query that ran into the server's limits,
/// which leaves parts of the area empty).
pub fn osm_from_overpass_json(reader: impl Read) -> Result<(OsmData, usize), OsmFetchError> {
    let answer: Answer = serde_json::from_reader(reader)?;
    if let Some(remark) = answer.remark {
        return Err(OsmFetchError::Remark(remark));
    }
    let mut data = OsmData::default();
    let mut skipped = 0;
    for element in answer.elements {
        skipped += take_element(element, &mut data);
    }
    Ok((data, skipped))
}

/// The agent the query is sent with: `https` only, unless `endpoint` is a plain `http` address (the server the
/// tests run on this machine).
fn agent_for(endpoint: &str) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(!endpoint.starts_with("http://"))
        .max_redirects(5)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_mins(30)))
        .timeout_connect(Some(Duration::from_secs(30)))
        .user_agent(concat!("naves/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// Sends `query` to `endpoint` as the form field `data` and returns the answer, at most [`MAX_ANSWER_BYTES`] bytes,
/// through three tries.
///
/// # Errors
///
/// [`FetchError::Http`] if the request fails or the answer is larger than [`MAX_ANSWER_BYTES`].
fn download(agent: &ureq::Agent, endpoint: &str, query: &str) -> Result<Vec<u8>, FetchError> {
    let response = with_tries(endpoint, || {
        let response = agent.post(endpoint).send_form([("data", query)])?;
        match response.status().as_u16() {
            200 => Ok(response),
            code => Err(ureq::Error::StatusCode(code)),
        }
    })?;
    let mut body = response.into_body();
    let mut reader = body
        .with_config()
        .limit(MAX_ANSWER_BYTES.saturating_add(1))
        .reader();
    let mut bytes = Vec::new();
    let mut limited = Limited::new(&mut bytes, MAX_ANSWER_BYTES);
    std::io::copy(&mut reader, &mut limited).map_err(|e| {
        if limited.exceeded {
            too_large(endpoint, MAX_ANSWER_BYTES)
        } else {
            http_error(endpoint, e)
        }
    })?;
    Ok(bytes)
}

/// Whether the project has a copy that an import made from the extracts.
fn has_copy(project_dir: &Path) -> bool {
    project_dir.join(COPY_PBF).exists() || project_dir.join(COPY_MANIFEST).exists()
}

/// Fetches the OpenStreetMap data of the area of `project` from `endpoint`, writes it as [`OVERPASS_PBF`], lists
/// that file in `sources.osm` of `naves.toml` and imports it into the project's own copy.
///
/// The area is the one [`import_window`] gives (the map plus 1 km on every side). The extract is written atomically;
/// `naves.toml` is saved only when the file is not listed yet. A copy that already exists is read again (the
/// extracts changed) rather than extended, which a plain import refuses for a changed extract. `progress` gets short
/// lines about what happens; it is only called from the calling thread.
///
/// # Errors
///
/// [`OsmFetchError`] if the window cannot be projected, the request fails, the answer is larger than
/// [`MAX_ANSWER_BYTES`] or unusable, the answer holds no element of the area, the extract cannot be written, the
/// project cannot be saved, or the import fails.
pub fn fetch_osm(
    project_dir: &Path,
    project: &Project,
    endpoint: &str,
    progress: &dyn Fn(&str),
) -> Result<PathBuf, OsmFetchError> {
    let window = import_window(project)?;
    let query = overpass_query(&window);
    progress(&format!(
        "asking {endpoint} for the OpenStreetMap data of {:.5}..{:.5} N, {:.5}..{:.5} E",
        window.south, window.north, window.west, window.east
    ));
    let agent = agent_for(endpoint);
    let answer = download(&agent, endpoint, &query)?;

    let (data, skipped) = osm_from_overpass_json(answer.as_slice())?;
    if skipped > 0 {
        progress(&format!(
            "left out {skipped} element(s) of the answer that cannot be used"
        ));
    }
    if data.nodes.is_empty() && data.ways.is_empty() && data.relations.is_empty() {
        return Err(FetchError::Service {
            source_id: "Overpass".to_string(),
            why: format!("{endpoint} answered with no OpenStreetMap element for the map's area"),
        }
        .into());
    }

    // the box of the query is the area the extract holds, so a copy made from it covers the map
    let asked = query_window(&window);
    let header = PbfHeader {
        replication_timestamp: None,
        bbox: Some((asked.south, asked.west, asked.north, asked.east)),
    };
    let mut pbf = Vec::new();
    write_pbf(&data, &header, &mut pbf)?;
    let relative = PathBuf::from(OVERPASS_PBF);
    let path = project_dir.join(&relative);
    write_atomic(&path, &pbf)?;
    progress(&format!(
        "wrote {OVERPASS_PBF} ({} nodes, {} ways, {} relations)",
        data.nodes.len(),
        data.ways.len(),
        data.relations.len()
    ));

    // read again: the project may have been changed while the answer was downloaded
    let mut project = Project::load(project_dir)?;
    if !project.sources.osm.contains(&relative) {
        project.sources.osm.push(relative.clone());
        project.save(project_dir)?;
    }
    // the extract was just written, so a copy made from an older one is stale: it is read again, which a plain
    // import refuses to do for an extract that changed
    let report = import_with(project_dir, &project, has_copy(project_dir), progress)?;
    for warning in &report.warnings {
        progress(&format!("warning: {warning}"));
    }
    Ok(relative)
}
